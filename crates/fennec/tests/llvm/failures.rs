//! Failures: `except`, `else`, `?`, crashes, and what a failure says and where it stops the program.

use std::path::Path;
use std::process::Command;

use crate::executables::{FENNEC_DEADLINE, Running, Within};

use super::common::{
    apart_from, both, both_built_unpinned, counts_of, fennec, folder, measured_asan_options, outcome,
    pinned_outcome, printed_and_counts, printed_by, prints_built_checking_proofs_too, prints_holding_nothing,
    prints_in_both_builds, read_until_its_last_use, ready, same_as_expected_in_both_builds, same_as_pinned,
};

/// The same message, at the same place, with the same part underlined as pinned: all of standard
/// error down to its notes, which native code gives for a failure in a function, naming it and its
/// caller, where the pinned outcome of a failing write doesn't.
fn same_place_as_pinned(name: &str, source: &str) -> std::io::Result<()> {
    let ((ours_out, ours_err, ours_code), (jit_out, jit_err, jit_code)) = both(name, source)?;
    assert_eq!((ours_out, ours_code), (jit_out, jit_code));
    let place = |err: &str| -> Vec<String> {
        let mut place: Vec<String> =
            err.lines().take_while(|line| !line.trim_start().starts_with("= ")).map(str::to_owned).collect();
        // The gutter's blank line goes above the notes, and so only with them.
        if place.last().is_some_and(|line| line.trim() == "|") {
            place.pop();
        }
        place
    };
    assert_eq!(place(&ours_err), place(&jit_err));
    Ok(())
}

/// What fails with `bytes` says what was pinned.
#[test]
fn bytes_fail_as_pinned() -> std::io::Result<()> {
    if !ready() {
        return Ok(());
    }
    for (name, call) in [
        ("bytes_past_end", "bytes([1, 2])[2]"),
        ("bytes_before_start", "bytes([1, 2])[-3]"),
        ("bytes_too_big", "bytes([1, 256])"),
        ("bytes_negative", "bytes([-1])"),
    ] {
        same_as_pinned(
            name,
            &format!(
                "def main(stdout: Stdout):
    stdout.print(1)
    stdout.print({call})
"
            ),
        )?;
    }
    Ok(())
}

/// `fail` and `?` leave a `for mut` loop as `return` does: the item it's on is written back first.
#[test]
fn failing_out_of_a_for_mut_loop_writes_the_item_back() -> std::io::Result<()> {
    if !ready() {
        return Ok(());
    }
    let shared = r#"error Bad:
    why: str

struct Unit:
    tags: list[int]
    hp: int

def maybe(at: int) -> int fails Bad:
    if at == 1:
        fail Bad("from a call")
    return at

def by_fail(ref units: list[Unit], at: int) -> int fails Bad:
    for ref unit in units:
        unit.tags.append(at)
        unit.hp += 1
        if unit.hp == 2:
            fail Bad("stop")
    return 0

def by_try(ref units: list[Unit]) -> int fails Bad:
    for ref unit in units:
        unit.tags.append(8)
        unit.hp += maybe(unit.hp)?
    return 0

def main(stdout: Stdout):
    mut units = [Unit([1], 0), Unit([2], 1), Unit([3], 5)]
    by_fail_value = by_fail(ref units, 9) except Bad(): -1
    stdout.print(by_fail_value, units)
    mut others = [Unit([1], 0), Unit([2], 1), Unit([3], 5)]
    by_try_value = by_try(ref others) except Bad(): -2
    stdout.print(by_try_value, others)
"#;
    same_as_pinned("failing_out_of_for_mut", shared)?;
    // Out of two loops at once, held to its pinned outcome.
    let nested = "error Bad:\n    why: str\n\ndef nested(ref grid: list[list[int]]) -> int fails Bad:\n    for ref row in grid:\n        for ref cell in row:\n            cell += 1\n            if cell == 5:\n                fail Bad(\"inner\")\n    return 0\n\ndef main(stdout: Stdout):\n    mut grid = [[1, 2], [4, 7], [9]]\n    nested_value = nested(ref grid) except Bad(): -3\n    stdout.print(nested_value, grid)\n";
    let dir = folder("failing_out_of_two_loops")?;
    let program = dir.join("two_loops.fen");
    std::fs::write(&program, nested)?;
    let (program, executable) = (program.to_string_lossy().into_owned(), dir.join("two_loops"));
    let built = fennec(&["build", &program, "-o", &executable.to_string_lossy()], &dir)?;
    assert!(built.status.success(), "{}", String::from_utf8_lossy(&built.stderr));
    let ours = apart_from(&dir, outcome(&Command::new(&executable).output_within()?));
    let pinned_outcome = pinned_outcome("two_loops")?;
    std::fs::remove_dir_all(&dir)?;
    assert_eq!(ours, pinned_outcome);
    assert_eq!(ours.0, "-3 [[2, 3], [5, 7], [9]]\n");
    Ok(())
}

/// `else:` after a call that gives nothing back when it doesn't fail, as `conn.write(...)` does:
/// the block runs only when it fails, leaving by `continue`, `break` or `return`. It once wasn't
/// lowered, as "a value of type nothing".
#[test]
fn else_after_a_call_that_gives_nothing_matches_what_was_pinned() -> std::io::Result<()> {
    if !ready() {
        return Ok(());
    }
    same_as_expected_in_both_builds(
        "else_on_nothing",
        "error Odd:
    n: int

def check(n: int) fails Odd:
    if n % 2 == 1:
        fail Odd(n=n)

def first_odd(limit: int) -> int:
    mut at = 0
    while at < limit:
        check(at) except Odd():
            return at
        at += 1
    return -1

def main(stdout: Stdout):
    mut kept = 0
    for n in range(6):
        check(n) except Odd():
            continue
        kept += 1
    mut seen = 0
    for n in [2, 4, 5, 6]:
        check(n) except Odd():
            break
        seen += 1
    stdout.print(kept, seen, first_odd(10), first_odd(0))
",
    )
}

/// An `except` block that gives a value: `except why:` with what failed in it, an `else:` after
/// a `None`, `case` arms on the failure before the value, and one that leaves.
#[test]
fn an_else_block_gives_the_value_on_its_last_line() -> std::io::Result<()> {
    if !ready() {
        return Ok(());
    }
    prints_in_both_builds(
        "else_block_value",
        ELSE_BLOCK_VALUE,
        "failed: big\n0\nno world\n1\n2\nnot there\n-1\n0\n4\n",
    )
}

const ELSE_BLOCK_VALUE: &str = r#"error Bad:
    why: str

struct World:
    size: int

def risky(n: int) -> int fails Bad:
    if n > 5:
        fail Bad("big")
    return n

def load(n: int) -> World fails Bad:
    if n > 5:
        fail Bad("no world")
    return World(size=n)

def find(names: list[str], name: str) -> int?:
    for at, held in enumerate(names):
        if held == name:
            return at
    return None

def main(stdout: Stdout):
    small = risky(9) except why:
        stdout.print(f"failed: {why.why}")
        0
    stdout.print(small)
    world = load(8) except why:
        case Bad(text):
            stdout.print(text)
            World(size=1)
    stdout.print(world.size)
    kept = load(2) except Bad():
        World(size=-1)
    stdout.print(kept.size)
    where = find(["a", "b"], "c") else:
        stdout.print("not there")
        -1
    stdout.print(where)
    for turn in range(3):
        held = risky(turn * 4) except Bad():
            continue
        stdout.print(held)
"#;

/// `except` handles a failure natively in each of its forms: any failure named, `case` arms under
/// the name, one case on the line giving a value or leaving, a bare call's, and a `with` source's
/// cleanup, `lend x except:`.
#[test]
fn except_handles_a_failure_in_each_form() -> std::io::Result<()> {
    if !ready() {
        return Ok(());
    }
    prints_in_both_builds(
        "except_forms",
        EXCEPT_FORMS,
        "failed: big\n0\nlong 9\n8080\n-1\nskipped 2: two\nrolled back\ninside 1\n",
    )
}

/// `case _: fail why` passes up only what the earlier cases left, the set of errors made smaller:
/// two of three left, and one error left once each case of an error with cases is taken.
const EXCEPT_NARROWS: &str = r#"error Finished:
    at: int

error Gone:
    path: str

error Bad:
    line: int

error Net:
    Closed
    Timeout(seconds: int)

def load(n: int) -> int fails Finished | Gone | Bad:
    if n == 1:
        fail Finished(at=1)
    if n == 2:
        fail Gone(path="x")
    if n == 3:
        fail Bad(line=3)
    return n

def read(n: int) -> int fails Net | Bad:
    if n == 1:
        fail .Closed
    if n == 2:
        fail .Timeout(seconds=2)
    if n == 3:
        fail Bad(line=3)
    return n

def first(n: int) -> int fails Gone | Bad:
    x = load(n) except why:
        case Finished(at):
            at * 10
        case _:
            fail why
    return x

def cases(n: int) -> int fails Bad:
    x = read(n) except why:
        case .Closed:
            0
        case .Timeout(seconds):
            seconds
        case _:
            fail why
    return x

def main(stdout: Stdout):
    for n in range(5):
        got = first(n) except why:
            case Gone(path):
                stdout.print(f"gone {path}")
                -1
            case Bad(line):
                stdout.print(f"bad {line}")
                -2
        stdout.print(got)
        more = cases(n) except why:
            stdout.print(f"cases failed: {why.line}")
            -3
        stdout.print(more)
    return
"#;

/// A failure `except why:`'s earlier cases left is passed up as the smaller set it is, and the
/// caller's cases each find their own error in it.
#[test]
fn what_earlier_except_cases_left_is_failed_with_as_the_smaller_set() -> std::io::Result<()> {
    if !ready() {
        return Ok(());
    }
    prints_in_both_builds(
        "except_narrows",
        EXCEPT_NARROWS,
        "0\n0\n10\n0\ngone x\n-1\n2\nbad 3\n-2\ncases failed: 3\n-3\n4\n4\n",
    )
}

const EXCEPT_FORMS: &str = r#"error Bad:
    Empty
    Long(size: int)

error Big:
    why: str

def risky(n: int) -> int fails Big:
    if n > 5:
        fail Big("big")
    return n

def load(n: int) -> int fails Bad:
    if n == 0:
        fail .Empty
    if n > 5:
        fail .Long(size=n)
    return n

def act(n: int) fails Big:
    if n == 2:
        fail Big("two")

def guarded(stdout: Stdout) -> with int fails Big:
    lend 1 except:
        stdout.print("rolled back")

def first(n: int) -> int:
    x = risky(n) except Big(): return -1
    return x

def used(stdout: Stdout) fails Big:
    with guarded(stdout)? as one:
        fail Big(f"inside {one}")

def main(stdout: Stdout):
    small = risky(9) except why:
        stdout.print(f"failed: {why.why}")
        0
    stdout.print(small)
    sized = load(9) except why:
        case .Long(size):
            stdout.print(f"long {size}")
            size
        case .Empty:
            0
    port = risky(7) except Big(): 8080
    stdout.print(port)
    stdout.print(first(9))
    for turn in range(4):
        act(turn) except why:
            stdout.print(f"skipped {turn}: {why.why}")
    used(stdout) except why:
        stdout.print(why.why)
    _ = sized
"#;

/// On what can fail as well as give `None`, `?` passes the failure up and `else` handles the
/// `None`, and `except why:` handles only the failure, its block giving a value that may be `None`.
#[test]
fn a_failure_and_a_none_are_handled_apart() -> std::io::Result<()> {
    if !ready() {
        return Ok(());
    }
    prints_in_both_builds("failure_and_none", FAILURE_AND_NONE, "1 -1 -9\nfailed: broken\nTrue\n1\n")
}

const FAILURE_AND_NONE: &str = r#"error Bad:
    why: str

struct Entry:
    size: int

def cached(n: int) -> Entry? fails Bad:
    if n > 5:
        fail Bad("broken")
    if n > 2:
        return None
    return Entry(size=n)

def lookup(n: int) -> int fails Bad:
    entry = cached(n)? else Entry(size=-1)
    return entry.size

def main(stdout: Stdout):
    lookup_value = lookup(1) except Bad(): -9
    lookup_value2 = lookup(3) except Bad(): -9
    lookup_value3 = lookup(7) except Bad(): -9
    stdout.print(lookup_value, lookup_value2, lookup_value3)
    held = cached(7) except why:
        stdout.print(f"failed: {why.why}")
        None
    stdout.print(held is None)
    other = cached(1) except Bad():
        Entry(size=0)
    found = other else Entry(size=-2)
    stdout.print(found.size)
"#;

#[test]
fn what_a_mut_argument_changes_fails_as_it_should() -> std::io::Result<()> {
    if !ready() {
        return Ok(());
    }
    for (name, source) in [
        (
            "given_mut_fails_1",
            r"def shrunk(ref xs: list[int]):
    _ = xs.pop()

def main(stdout: Stdout):
    mut xs = [1, 2, 3]
    for at in range(len(xs)):
        stdout.print(xs[at])
        shrunk(ref xs)
",
        ),
        (
            "given_mut_fails_2",
            r"struct Box:
    items: list[int]

    def fewer(ref self):
        _ = self.items.pop()

def main(stdout: Stdout):
    mut box = Box([1, 2, 3])
    for at in range(len(box.items)):
        stdout.print(box.items[at])
        box.fewer()
",
        ),
        (
            "given_mut_fails_3",
            r"def huge(ref value: int):
    value = 9223372036854775807

def main(stdout: Stdout):
    mut big = 1
    small = big + 1
    huge(ref big)
    stdout.print(small)
    stdout.print(big + 1)
",
        ),
        (
            "given_mut_fails_4",
            r"def zero(ref value: int):
    value = 0

def main(stdout: Stdout):
    mut n = 5
    stdout.print(10 // n)
    zero(ref n)
    stdout.print(10 // n)
",
        ),
        (
            "given_mut_fails_5",
            r"def bumped(ref at: int):
    at += 100

def main(stdout: Stdout):
    mut xs = [1, 2, 3]
    for at in range(len(xs)):
        mut i = at
        stdout.print(xs[i])
        bumped(ref i)
        stdout.print(xs[i])
",
        ),
    ] {
        same_as_expected_in_both_builds(name, source)?;
    }
    Ok(())
}

/// The order things happen in stays as it's written when the list is taken at its append: a key
/// that isn't there fails before the argument is made, and an argument that crashes leaves the
/// list as it was, in a function that owns the dict, where nothing may be left behind, and under
/// a lock, where the rollback puts back what was there. It prints what the reference evaluator
/// prints, on one thread and on four, with nothing left, and the same with a branch in each
/// argument, which puts the append in a later block than the read.
#[test]
fn an_argument_that_crashes_leaves_the_list_it_was_for_as_it_was() -> std::io::Result<()> {
    if !ready() || !crate::executables::threads_runtime_built() {
        return Ok(());
    }
    let dir = folder("appended_through_a_dict_crashes")?;
    let program = dir.join("appended_through_a_dict.fen");
    let straight = include_str!("../fixtures/workers/appended_through_a_dict.fen").to_owned();
    let mut branching = straight.clone();
    for (argument, whole) in [
        ("after=len(self.named[key].items))", " if at < 50 else \"never\""),
        ("loud(stdout, text=\"never\")", " if len(held.named) > 1 else \"nor this\""),
    ] {
        assert_eq!(straight.matches(argument).count(), 1, "{argument}");
        branching = branching.replace(argument, &format!("{argument}{whole}"));
    }
    let (path, executable) = (program.to_string_lossy().into_owned(), dir.join("appended_through_a_dict"));
    let output = executable.to_string_lossy().into_owned();
    let ways = [&[][..], &["--release"][..]];
    for (source, how) in [&straight, &branching].into_iter().flat_map(|source| ways.map(|how| (source, how)))
    {
        std::fs::write(&program, source)?;
        let args: Vec<&str> =
            ["build"].into_iter().chain(how.iter().copied()).chain([path.as_str(), "-o", &output]).collect();
        let built = fennec(&args, &dir)?;
        assert!(built.status.success(), "{}", String::from_utf8_lossy(&built.stderr));
        for threads in ["1", "4"] {
            let ran = Command::new(&executable)
                .env("FENNEC_COUNTS", "1")
                .env("FENNEC_THREADS", threads)
                .output_within()?;
            let printed = String::from_utf8_lossy(&ran.stdout).into_owned();
            let wanted = include_str!("../fixtures/workers/appended_through_a_dict.out");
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

#[test]
fn changing_through_a_place_copies_nothing_when_nothing_else_holds_it() -> std::io::Result<()> {
    if !ready() {
        return Ok(());
    }
    let types = "struct Inner:\n    tags: list[int]\n\n    def grow(ref self, value: int):\n        self.tags.append(value)\n\nstruct Unit:\n    hp: int\n    tags: list[int]\n    inner: Inner\n\n    def grow(ref self, value: int):\n        self.tags.append(value)\n\nstruct Band:\n    units: list[Unit]\n\n    def grow(ref self, at: int, value: int):\n        self.units[at].grow(value)\n        self.units[at].inner.grow(value)\n\ndef unit() -> Unit:\n    return Unit(0, [], Inner([]))\n\ndef main(stdout: Stdout):\n";
    for (name, body) in [
        (
            "item",
            "    mut xs = [unit(), unit()]\n    for n in range(2000):\n        xs[n % 2].grow(n)\n    stdout.print(len(xs[0].tags))\n",
        ),
        (
            "deep",
            "    mut xs = [unit(), unit()]\n    for n in range(2000):\n        xs[n % 2].inner.grow(n)\n    stdout.print(len(xs[0].inner.tags))\n",
        ),
        (
            "grid",
            "    mut grid = [[unit()], [unit()]]\n    for n in range(2000):\n        grid[n % 2][0].grow(n)\n        grid[n % 2][-1].inner.grow(n)\n    stdout.print(len(grid[0][0].tags))\n",
        ),
        (
            "method",
            "    mut band = Band([unit(), unit()])\n    for n in range(2000):\n        band.grow(n % 2, n)\n    stdout.print(len(band.units[0].tags))\n",
        ),
    ] {
        let counts = counts_of(&format!("place_{name}"), &format!("{types}{body}"))?;
        assert!(counts.starts_with("copies 0 "), "{name}: {counts}");
    }
    Ok(())
}

/// `self.rows[at].append(self.next())`, where what's added changes the same struct, copies nothing:
/// the list is read again after `self.next()`, just before it changes. And a change through a
/// type's own `[]`, which copies what it gives, keeps what working out its value changed beside it.
#[test]
fn a_change_whose_value_changes_the_same_struct_copies_nothing_and_loses_nothing() -> std::io::Result<()> {
    if !ready() {
        return Ok(());
    }
    let source = r#"struct Unit:
    tags: list[str]

    def add(ref self, tag: str): self.tags.append(tag)

struct Line:
    cells: list[int]

    def [](self, at: int) -> int: return self.cells[at]
    def []=(ref self, at: int, value: int): self.cells[at] = value

struct Grid:
    lines: list[Line]

    def [](self, at: int) -> Line: return self.lines[at]
    def []=(ref self, at: int, value: Line): self.lines[at] = value

struct Book:
    rows: dict[int, list[str]]
    units: list[Unit]
    grid: Grid
    count = 0

    def next(ref self) -> str:
        self.count += 1
        return f"{self.count}"

    def moved(ref self) -> int:
        self.grid[0][0] += 10
        return 1

    def fill(ref self, at: int):
        self.rows[at].append(self.next())
        self.units[at].tags.append(self.next())
        self.units[at].add(self.next())

    def sum(ref self): self.grid[0][1] += self.moved()

def main(stdout: Stdout):
    mut book = Book({0: [], 1: []}, [Unit([]), Unit([])], Grid([Line([0, 0])]))
    for turn in range(100): book.fill(turn % 2)
    stdout.print([len(row) for row in book.rows.values()], [len(unit.tags) for unit in book.units])
    stdout.print(book.rows[1][-1], book.units[1].tags[-2:])
    for _ in range(100): book.sum()
    stdout.print(book.grid)
"#;
    let filled = "[50, 50] [100, 100]\n298 [\"299\", \"300\"]\n";
    let summed = format!("{filled}Grid(lines=[Line(cells=[1000, 100])])\n");
    assert_eq!(printed_by("value_changes_struct", source)?, summed);
    let source = source.replace("range(100): book.sum()", "range(0): book.sum()");
    let counts = counts_of("value_changes_struct_counts", &source)?;
    assert!(counts.starts_with("copies 0 ") && counts.ends_with(" live 0"), "{counts}");
    Ok(())
}

/// A failure that leaves a `ref` case from deep inside it, as a `?` in a `while`'s condition or
/// after `and`, puts the case back with the case's own names, though a loop or a case inside
/// names something the same: what the case holds, not what's in sight where the failure is.
#[test]
fn a_ref_case_is_put_back_with_its_own_names_on_a_failure_from_deep_inside() -> std::io::Result<()> {
    if !ready() {
        return Ok(());
    }
    prints_in_both_builds(
        "ref_case_failed_deep",
        r#"error Oops:
    code: int

enum Kind:
    Slider(value: int)
    Empty

enum Named:
    Leaf(name: str)
    Pair(left: Named, name: str)

def small(count: int) -> bool fails Oops:
    if count > 1:
        fail Oops(code=count)
    return count < 1

def bump(ref kind: Kind) fails Oops:
    match kind:
        case .Slider(ref value):
            value = 100
            for value in [5]:
                while small(value)?:
                    pass
        case _:
            pass

def renamed(ref named: Named, deep: bool) fails Oops:
    match named:
        case .Pair(ref left, ref name):
            name = "outer"
            match left:
                case .Leaf(ref name):
                    name = "inner"
                    if deep and small(7)?:
                        pass
                case _:
                    pass
        case _:
            pass

def main(stdout: Stdout):
    mut kind = Kind.Slider(value=0)
    bump(ref kind) except why:
        stdout.print(why.code)
    mut named = Named.Pair(left=.Leaf(name="a"), name="b")
    renamed(ref named, deep=True) except why:
        stdout.print(why.code)
    stdout.print(kind, named)
"#,
        "5\n7\nKind.Slider(value=100) Named.Pair(left=Named.Leaf(name=\"inner\"), name=\"outer\")\n",
    )
}

/// A failure that leaves a `ref` case from deep inside a `for ref` loop in it writes the loop's item
/// back before the case is put back, so what the loop changed is kept: at a `?` in a `while`'s
/// condition, in a later `elif`'s, after `and` or `or`, and in a `parallel` loop's round. Loops
/// inside loops write back the innermost first.
#[test]
fn a_for_ref_item_is_written_back_before_its_ref_case_on_a_failure_from_deep_inside() -> std::io::Result<()> {
    if !ready() {
        return Ok(());
    }
    prints_in_both_builds(
        "for_ref_in_ref_case_failed_deep",
        FOR_REF_FAILED_DEEP,
        "11\n21\n31\n41\n51\n61\n\
         Bag.Full(counts=[11, 2]) Bag.Full(counts=[21, 2]) Bag.Full(counts=[31, 2]) \
         Bag.Full(counts=[41, 2]) Bag.Full(counts=[51, 2])\n\
         Grid.Rows(rows=[[61, 2], [3]])\n",
    )
}

const FOR_REF_FAILED_DEEP: &str = r"error Oops:
    code: int

enum Bag:
    Full(counts: list[int])
    Empty

enum Grid:
    Rows(rows: list[list[int]])
    Blank

def small(count: int) -> bool fails Oops:
    if count > 5:
        fail Oops(code=count)
    return count < 0

def by_while(ref bag: Bag) fails Oops:
    match bag:
        case .Full(ref counts):
            for ref count in counts:
                count += 10
                while small(count)?:
                    pass
        case _:
            pass

def by_elif(ref bag: Bag) fails Oops:
    match bag:
        case .Full(ref counts):
            for ref count in counts:
                count += 20
                if count < 0:
                    pass
                elif small(count)?:
                    pass
        case _:
            pass

def by_and(ref bag: Bag) fails Oops:
    match bag:
        case .Full(ref counts):
            for ref count in counts:
                count += 30
                if count > 0 and small(count)?:
                    pass
        case _:
            pass

def by_or(ref bag: Bag) fails Oops:
    match bag:
        case .Full(ref counts):
            for ref count in counts:
                count += 40
                if count < 0 or small(count)?:
                    pass
        case _:
            pass

def by_round(ref bag: Bag) fails Oops:
    match bag:
        case .Full(ref counts):
            for ref count in counts:
                count += 50
                for each in parallel([count]):
                    _ = small(each)?
        case _:
            pass

def nested(ref grid: Grid) fails Oops:
    match grid:
        case .Rows(ref rows):
            for ref row in rows:
                for ref cell in row:
                    cell += 60
                    while small(cell)?:
                        pass
        case _:
            pass

def main(stdout: Stdout):
    mut first = Bag.Full(counts=[1, 2])
    by_while(ref first) except why:
        stdout.print(why.code)
    mut second = Bag.Full(counts=[1, 2])
    by_elif(ref second) except why:
        stdout.print(why.code)
    mut third = Bag.Full(counts=[1, 2])
    by_and(ref third) except why:
        stdout.print(why.code)
    mut fourth = Bag.Full(counts=[1, 2])
    by_or(ref fourth) except why:
        stdout.print(why.code)
    mut fifth = Bag.Full(counts=[1, 2])
    by_round(ref fifth) except why:
        stdout.print(why.code)
    mut grid = Grid.Rows(rows=[[1, 2], [3]])
    nested(ref grid) except why:
        stdout.print(why.code)
    stdout.print(first, second, third, fourth, fifth)
    stdout.print(grid)
";

/// What a failure from deep inside a `ref` case leaves inside it is left once, the last first, and
/// before the case is put back: a lock's changes are rolled back and it's given back, a generator's
/// source is closed, and the `for ref` loop around them writes its item back.
#[test]
fn a_failure_leaves_what_s_inside_a_ref_case_once_before_putting_it_back() -> std::io::Result<()> {
    if !ready() {
        return Ok(());
    }
    prints_built_checking_proofs_too(
        "lock_in_ref_case_failed_deep",
        LOCK_IN_REF_CASE,
        "71\n[]\nBag.Full(counts=[71, 2])\n",
    )?;
    prints_in_both_builds(
        "generator_in_ref_case_failed_deep",
        GENERATOR_IN_REF_CASE,
        "closed inner\nOops(code=82)\nBag.Full(counts=[82, 2])\n",
    )
}

const LOCK_IN_REF_CASE: &str = r"error Oops:
    code: int

enum Bag:
    Full(counts: list[int])
    Empty

def small(count: int) -> bool fails Oops:
    if count > 5:
        fail Oops(code=count)
    return count < 0

def by_lock(ref bag: Bag, seen: shared list[int]) fails Oops:
    match bag:
        case .Full(ref counts):
            for ref count in counts:
                count += 70
                lock seen as ref held:
                    held.append(count)
                    while small(count)?:
                        pass
        case _:
            pass

def main(stdout: Stdout):
    shared seen = list[int]()
    mut bag = Bag.Full(counts=[1, 2])
    by_lock(ref bag, seen) except why:
        stdout.print(why.code)
    lock seen as now:
        stdout.print(now)
    stdout.print(bag)
";

const GENERATOR_IN_REF_CASE: &str = r#"error Oops:
    code: int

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

def let_go(ref bag: Bag, stdout: Stdout) fails Oops:
    match bag:
        case .Full(ref counts):
            for ref count in counts:
                for step in held("inner", stdout):
                    count += 80 + step
                    while small(count)?:
                        pass
        case _:
            pass

def main(stdout: Stdout):
    mut bag = Bag.Full(counts=[1, 2])
    let_go(ref bag, stdout) except why:
        stdout.print(why)
    stdout.print(bag)
"#;

/// A print that fails stops the program there, as anything that fails does. Its standard output
/// is a file it may only write 512 bytes of (`ulimit -f 1`, with the signal for passing that
/// ignored), so writing fails once a run has kept enough to write out: what comes after the loop
/// never runs, and the failure says why. It used to carry on and say so only at the end.
#[cfg(unix)]
#[test]
fn a_print_that_fails_stops_the_program() -> std::io::Result<()> {
    if !ready() {
        return Ok(());
    }
    let source = "def main(stdout: Stdout, stderr: Stderr):\n    for i in range(100000):\n        stdout.print(i)\n    stderr.write_line(\"went on\")?\n    return\n";
    for how in [&[][..], &["--release"][..]] {
        let dir = folder("print_fails")?;
        let (program, executable) = (dir.join("prints.fen"), dir.join("prints"));
        std::fs::write(&program, source)?;
        let built = crate::executables::fennec_command()
            .arg("build")
            .args(how)
            .arg(&program)
            .arg("-o")
            .arg(&executable)
            .env("FENNEC_HOME", &dir)
            .output_before(FENNEC_DEADLINE)?;
        assert!(built.status.success(), "{}", String::from_utf8_lossy(&built.stderr));
        let ran = Command::new("sh")
            .arg("-c")
            .arg("trap '' XFSZ; ulimit -f 1; exec \"$0\" > \"$1\"")
            .arg(&executable)
            .arg(dir.join("printed.txt"))
            .output_within()?;
        std::fs::remove_dir_all(&dir)?;
        let err = String::from_utf8_lossy(&ran.stderr);
        assert!(err.starts_with("error: couldn't write output"), "{how:?}: {err}");
        assert!(!err.contains("went on"), "{how:?}: {err}");
        assert_eq!(ran.status.code(), Some(1), "{how:?}: {err}");
    }
    Ok(())
}

/// A program whose standard output is closed early, as `program | head -c1` closes it, stops at
/// the print that fails and says why, with exit code 1, rather than being ended by SIGPIPE with
/// nothing said. A native program ignores SIGPIPE from its start, as a Rust one does, so it's the
/// same whether or not it ever runs another program.
#[cfg(unix)]
#[test]
fn a_program_piped_into_head_stops_at_the_print_that_fails() -> std::io::Result<()> {
    use std::io::Read as _;
    if !ready() {
        return Ok(());
    }
    let source = "def main(stdout: Stdout, stderr: Stderr):\n    for i in range(10000000):\n        stdout.print(i)\n    stderr.write_line(\"went on\")?\n    return\n";
    for how in [&[][..], &["--release"][..]] {
        let dir = folder("piped_into_head")?;
        let (program, executable) = (dir.join("prints.fen"), dir.join("prints"));
        std::fs::write(&program, source)?;
        let built = crate::executables::fennec_command()
            .arg("build")
            .args(how)
            .arg(&program)
            .arg("-o")
            .arg(&executable)
            .env("FENNEC_HOME", &dir)
            .output_before(FENNEC_DEADLINE)?;
        assert!(built.status.success(), "{}", String::from_utf8_lossy(&built.stderr));
        let mut child = Command::new(&executable)
            .stdout(std::process::Stdio::piped())
            .stderr(std::process::Stdio::piped())
            .spawn()?;
        // What `head -c1` does: read one byte, then close the pipe.
        let mut first = [0_u8; 1];
        child.stdout.take().map_or(Ok(()), |mut out| out.read_exact(&mut first))?;
        let mut err = String::new();
        child.stderr.take().map_or(Ok(0), |mut said| said.read_to_string(&mut err))?;
        let status = child.wait()?;
        std::fs::remove_dir_all(&dir)?;
        assert_eq!(&first, b"0", "{how:?}");
        assert!(err.starts_with("error: couldn't write output"), "{how:?}: {err}");
        assert!(!err.contains("went on"), "{how:?}: {err}");
        assert_eq!(status.code(), Some(1), "{how:?}: {status:?} {err}");
    }
    Ok(())
}

/// A program that prints a little between waits stops at a print once its output can't be written,
/// and one whose last lines can't be says so as it ends. The waits write what's been printed, with
/// nothing to pass a failure to, so it was lost with the lines: a program printing between sleeps
/// ran on into a full disk or a closed pipe, to its end, and exited with 0.
#[cfg(unix)]
#[test]
fn output_a_wait_cant_write_stops_the_program() -> std::io::Result<()> {
    if !ready() {
        return Ok(());
    }
    let main = "from std.time import Clock\n\ndef main(stdout: Stdout, stderr: Stderr, clock: Clock):\n";
    let prints = "    for i in range(12):\n        stdout.print(i, \"a line of a hundred letters or so \" * 3)\n        clock.sleep(2ms)\n";
    let last = "    for i in range(4):\n        stdout.print(i)\n        clock.sleep(2ms)\n    stdout.print(\"a line of 1,250 letters. \" * 50)\n";
    // Past what it may write with prints to come, and at its last. What `ulimit -f 1` lets it write
    // is 512 bytes in some shells, as dash, and 1024 in others, as the `bash` that a Mac's `sh` is.
    let programs = [
        (format!("{main}{prints}    stderr.write_line(\"went on\")?\n    return\n"), false),
        (format!("{main}{last}    stderr.write_line(\"went on\")?\n    return\n"), true),
    ];
    for (source, to_its_end) in programs {
        let dir = folder("wait_cant_write")?;
        let (program, executable) = (dir.join("prints.fen"), dir.join("prints"));
        std::fs::write(&program, source)?;
        let built = crate::executables::fennec_command()
            .arg("build")
            .arg(&program)
            .arg("-o")
            .arg(&executable)
            .env("FENNEC_HOME", &dir)
            .output_before(FENNEC_DEADLINE)?;
        assert!(built.status.success(), "{}", String::from_utf8_lossy(&built.stderr));
        let ran = Command::new("sh")
            .arg("-c")
            .arg("trap '' XFSZ; ulimit -f 1; exec \"$0\" > \"$1\"")
            .arg(&executable)
            .arg(dir.join("printed.txt"))
            .output_within()?;
        std::fs::remove_dir_all(&dir)?;
        let err = String::from_utf8_lossy(&ran.stderr);
        assert!(err.contains("error: couldn't write output"), "{err}");
        assert_eq!(err.contains("went on"), to_its_end, "{err}");
        assert_eq!(ran.status.code(), Some(1), "{err}");
    }
    Ok(())
}

/// A product past the check is known not to have overflowed, which lets LLVM drop later checks:
/// one that does overflow still fails, from either sign, and one that doesn't goes on to its sums.
/// Two ints known not negative multiply unsigned: past `i64::MAX` and past `u64::MAX` both fail.
#[test]
fn a_product_that_overflows_still_fails_as_pinned() -> std::io::Result<()> {
    if !ready() {
        return Ok(());
    }
    let program = |a: &str, b: &str| {
        format!(
            "def scaled(i: int, j: int) -> float:\n    return 1.0 / float((i + j) * (i + j + 1) // 2 + i + 1)\n\ndef main(stdout: Stdout):\n    mut total = 0.0\n    for i in range(50):\n        for j in range(50):\n            total += scaled(i, j=j)\n    stdout.print(f\"{{total:.6f}}\")\n    big = {a}\n    stdout.print(big * {b})\n"
        )
    };
    for (name, a, b) in [
        ("product_fits", "3037000499", "3037000499"),
        ("product_too_big", "3037000500", "3037000500"),
        ("product_too_small", "-3037000500", "3037000500"),
        ("product_far_too_big", "4294967296", "4294967296"),
    ] {
        same_as_expected_in_both_builds(name, &program(a, b))?;
    }
    Ok(())
}

/// A number written out after `else` takes the size of the optional it stands in for where the
/// optional is a name known to be `None` (#2588), as it does where nothing is known: `0.1` here is
/// an `f32`, so three of it are the `f32` 0.3, not the `float` 0.30000000000000004.
#[test]
fn an_else_default_takes_the_size_of_a_name_known_to_be_none() -> std::io::Result<()> {
    if !ready() {
        return Ok(());
    }
    let printed = printed_by(
        "else_known_none",
        "def main(stdout: Stdout):
    found: f32? = None
    tiny: u8? = None
    level: f32 = found else 0.1
    stdout.print(level * 3.0, (tiny else 200) + 55)
",
    )?;
    assert_eq!(printed, "0.3 255\n");
    Ok(())
}

/// What doesn't fit a size stops the program, saying which size and what it holds: arithmetic
/// past either end, a negation, the one division that grows, and a conversion that doesn't fit,
/// a `u64` too big for an `int` and a float past an `f32`'s largest among them.
#[test]
fn what_overflows_a_size_stops_the_program() -> std::io::Result<()> {
    if !ready() {
        return Ok(());
    }
    let overflow =
        |size: &str, range: &str| format!("error: this calculation overflows {size}, which holds {range}");
    let past_f32 =
        |x: &str| format!("error: it doesn't fit in f32, which holds -3.4028235e+38 to 3.4028235e+38: {x}");
    for (at, (body, said)) in [
        ("x: i8 = -128\n    stdout.print(-x)", overflow("an i8", "-128 to 127")),
        ("big: i32 = 2147483647\n    stdout.print(big + 1)", overflow("an i32", "-2147483648 to 2147483647")),
        ("m: i32 = -2147483648\n    stdout.print(m // -1)", overflow("an i32", "-2147483648 to 2147483647")),
        ("p: u16 = 300\n    stdout.print(p * p)", overflow("a u16", "0 to 65535")),
        ("z: u8 = 0\n    stdout.print(z - 1)", overflow("a u8", "0 to 255")),
        (
            "n = 300\n    stdout.print(u8(n))",
            "error: it doesn't fit in u8, which holds 0 to 255: 300".to_owned(),
        ),
        (
            "n = -1\n    stdout.print(u32(n))",
            "error: it doesn't fit in u32, which holds 0 to 4294967295: -1".to_owned(),
        ),
        ("z: u64 = 0\n    stdout.print(z - 1)", overflow("a u64", "0 to 18446744073709551615")),
        ("stdout.print(5 - u64(6))", overflow("a u64", "0 to 18446744073709551615")),
        (
            "h: u64 = 9223372036854775807\n    stdout.print(4 * h)",
            overflow("a u64", "0 to 18446744073709551615"),
        ),
        (
            "x: u8 = 200\n    n = 9\n    stdout.print(x >> n)",
            "error: can't shift u8 by a count outside 0 to 7".to_owned(),
        ),
        (
            "x: u8 = 16\n    n = 60\n    stdout.print(x << n)",
            "error: can't shift u8 by a count outside 0 to 7".to_owned(),
        ),
        (
            "x: i32 = 2\n    n = 63\n    stdout.print(x << n)",
            "error: can't shift i32 by a count outside 0 to 31".to_owned(),
        ),
        (
            "h: u64 = 9223372036854775807\n    stdout.print(h * 3)",
            overflow("a u64", "0 to 18446744073709551615"),
        ),
        (
            "n = -1\n    stdout.print(u64(n))",
            "error: it doesn't fit in u64, which holds 0 to 18446744073709551615: -1".to_owned(),
        ),
        (
            "h: u64 = 9223372036854775807\n    stdout.print(i8(h))",
            "error: it doesn't fit in i8, which holds -128 to 127: 9223372036854775807".to_owned(),
        ),
        ("x = 1e300\n    stdout.print(f32(x))", past_f32("1e+300")),
        ("x = -3.5e38\n    stdout.print(f32(x))", past_f32("-3.5e+38")),
        (
            "h: u64 = 9223372036854775807\n    stdout.print(int(h + 1))",
            "error: it doesn't fit in int, which holds -9223372036854775808 to 9223372036854775807: \
             9223372036854775808"
                .to_owned(),
        ),
    ]
    .into_iter()
    .enumerate()
    {
        let name = format!("sized_overflow_{at}");
        let dir = folder(&name)?;
        let program = dir.join(format!("{name}.fen"));
        std::fs::write(&program, format!("def main(stdout: Stdout):\n    {body}\n"))?;
        let executable = dir.join(&name);
        let built =
            fennec(&["build", &program.to_string_lossy(), "-o", &executable.to_string_lossy()], &dir)?;
        assert!(built.status.success(), "{}", String::from_utf8_lossy(&built.stderr));
        let ran = Command::new(&executable).output_within()?;
        std::fs::remove_dir_all(&dir)?;
        assert!(!ran.status.success(), "{body}");
        assert_eq!(String::from_utf8_lossy(&ran.stderr).lines().next(), Some(said.as_str()), "{body}");
    }
    Ok(())
}

/// What comes from outside becomes a sized integer through `u8.from(x)?` and `u8.parse(text)?`,
/// which fail cleanly with an `InvalidValue` when it doesn't fit or isn't a whole number, where
/// `u8(x)` would stop the program.
#[test]
fn sized_integers_from_outside_fail_cleanly() -> std::io::Result<()> {
    if !ready() {
        return Ok(());
    }
    let printed = printed_by(
        "sized_from_outside",
        "def main(stdout: Stdout):
    from_value = u8.from(200) except InvalidValue(): u8(0)
    parse_value = u8.parse(\"17\") except InvalidValue(): u8(0)
    from_value2 = i8.from(-5) except InvalidValue(): i8(0)
    parse_value2 = u32.parse(\"4294967295\") except InvalidValue(): u32(0)
    stdout.print(from_value, parse_value, from_value2, parse_value2)
    for text in [\"300\", \"-1\", \"seven\"]:
        n = u8.parse(text) except problem:
            stdout.print(\"failed:\", problem.message())
            continue
        stdout.print(\"fit\", n)
    small = u8.parse(\"250\") except InvalidValue(): u8(0)
    sized = i16.from(40000) except InvalidValue(): i16(-1)
    stdout.print(small + 5, sized)
",
    )?;
    assert_eq!(
        printed,
        "200 17 -5 4294967295\n\
         failed: 300 doesn't fit in u8, which holds 0 to 255\n\
         failed: -1 doesn't fit in u8, which holds 0 to 255\n\
         failed: \"seven\" isn't an int\n\
         255 -1\n"
    );
    Ok(())
}

/// An index outside an array fails as one outside a list does, counting from the end too.
#[test]
fn an_index_outside_an_array_fails_as_pinned() -> std::io::Result<()> {
    if !ready() {
        return Ok(());
    }
    for (name, at) in [("array_past_the_end", "3"), ("array_before_the_start", "-4")] {
        let source = format!(
            "def main(stdout: Stdout):\n    values = array[int, 3]()\n    mut at = {at}\n    stdout.print(values[at + 0])\n"
        );
        same_as_expected_in_both_builds(name, &source)?;
    }
    Ok(())
}

/// A failure inside the standard library's own code is said to be where the program called it,
/// not somewhere in the standard library, as pinned: here `swap`'s index.
#[test]
fn a_failure_inside_std_points_at_the_call_as_pinned() -> std::io::Result<()> {
    if !ready() {
        return Ok(());
    }
    same_as_expected_in_both_builds(
        "std_failure_at_the_call",
        "def shuffled(xs: list[int]) -> list[int]:\n    mut out = xs\n    out.swap(0, 7)\n    return out\n\ndef main(stdout: Stdout):\n    stdout.print(shuffled([1, 2, 3]))\n",
    )
}

/// An arrow failing fewer ways than the function type it's given for, as one failing with
/// `Refused` where `() -> str fails Refused | Shut` goes, is made as failing all of them, natively:
/// passed to a function, with a parameter, given to a name typed as one, and a function named as a
/// value, written in as an arrow calling it.
#[test]
fn an_arrow_failing_fewer_ways_than_its_type_says_builds_natively() -> std::io::Result<()> {
    if !ready() {
        return Ok(());
    }
    prints_in_both_builds(
        "arrow_widened",
        r#"error Refused:
    code: int

error Shut:
    why: str

def capped(n: int) -> int fails Refused:
    if n < 0:
        fail Refused(code=n)
    return n

def closed(n: int) -> int fails Shut:
    if n > 5:
        fail Shut(why="big")
    return n

def only_refused() -> str fails Refused:
    return f"{capped(-3)?}"

def either(run: () -> str fails Refused | Shut) -> str:
    return run() except why:
        case Refused(code):
            f"refused {code}"
        case Shut(why=reason):
            f"shut {reason}"

def each(step: (int) -> int fails Refused | Shut, n: int) -> str:
    stepped = step(n) except why:
        case Refused(code):
            return f"refused {code}"
        case Shut(why=reason):
            return f"shut {reason}"
    return f"{stepped}"

def main(stdout: Stdout):
    stdout.print(either(only_refused), each(n => closed(n)? + 1, 9), each(n => closed(n)? + 1, 2))
    stdout.print(either(() => f"{capped(-1)?}"), either(() => f"{capped(2)?}"))
    run: () -> str fails Refused | Shut = () => f"{capped(-4)?}"
    stdout.print(either(run))
"#,
        "refused -3 shut big 3\nrefused -1 2\nrefused -4\n",
    )
}

/// An arrow function's `?` passes its failure up as the arrow's own, natively: a function taking
/// one that fails runs it twice, passing its failure on.
#[test]
fn an_arrow_functions_question_mark_passes_its_failure_up_natively() -> std::io::Result<()> {
    if !ready() {
        return Ok(());
    }
    prints_in_both_builds(
        "arrow_fails",
        r#"error Bad:
    why: str

def half(n: int) -> int fails Bad:
    if n < 0:
        fail Bad(why="neg")
    return n // 2

def twice(run: () -> int fails Bad) -> int fails Bad:
    return run()? + run()?

def main(stdout: Stdout) fails Bad:
    stdout.print(twice(() => half(8)? + 1)?)
    twice_value = twice(() => half(-2)?) except Bad(): 99
    stdout.print(twice_value)
"#,
        "10\n99\n",
    )
}

/// An arrow function that can fail, appended to a list of them, is kept as one, natively: each
/// passes its failure up when it's called, whether the list's type is written or worked out from
/// a later use (#2730).
#[test]
fn a_failing_arrow_appended_to_a_list_of_them_fails_when_called() -> std::io::Result<()> {
    if !ready() {
        return Ok(());
    }
    prints_in_both_builds(
        "arrow_appended",
        r#"error Shut:
    name: str

def number(name: str) -> int fails Shut:
    if name == "":
        fail Shut(name="empty")
    return len(name)

def total(makers: list[() -> int fails Shut]) -> int fails Shut:
    mut sum_so_far = 0
    for make in makers:
        sum_so_far += make()?
    return sum_so_far

def main(stdout: Stdout):
    mut written: list[() -> int fails Shut] = []
    written.append(() => number("ab")?)
    written.append(() => number("abc")?)
    kept = total(written) except Shut(): -1
    stdout.print(kept)
    mut worked_out = []
    worked_out.append(() => number("a")?)
    worked_out.append(() => number("")?)
    stopped = total(worked_out) except Shut(name): len(name)
    stdout.print(stopped)
"#,
        "5\n5\n",
    )
}

/// `except name:` gives the block what failed, and it still has to leave: by `return`, `continue`
/// or `fail`, here with a failure that's counted, after a call that gives nothing and one that
/// gives a value.
#[test]
fn else_as_names_what_failed() -> std::io::Result<()> {
    if !ready() {
        return Ok(());
    }
    let printed = printed_by(
        "else_as",
        "error Boom:
    reason: str

def risky(flag: int) -> str fails Boom:
    if flag == 0:
        fail Boom(reason=\"zero \" + str(flag))
    return \"fine \" + str(flag)

def nothing(flag: int) fails Boom:
    if flag == 0:
        fail Boom(reason=\"nothing \" + str(flag))

def run(flag: int, stdout: Stdout) -> str:
    text = risky(flag) except problem:
        stdout.print(\"saw\", problem.reason)
        return \"left\"
    nothing(flag) except trouble:
        stdout.print(\"also\", trouble.reason)
        return \"unreached\"
    return text

def again(stdout: Stdout) fails Boom:
    for flag in [1, 0, 2]:
        made = risky(flag) except problem:
            stdout.print(\"skip\", problem.reason)
            continue
        stdout.print(made)
    made = risky(0) except problem:
        fail problem
    stdout.print(made)

def main(stdout: Stdout):
    stdout.print(run(0, stdout))
    stdout.print(run(1, stdout))
    again(stdout) except problem:
        stdout.print(\"failed\", problem.reason)
        return
    stdout.print(\"ok\")
",
    )?;
    assert_eq!(printed, "saw zero 0\nleft\nfine 1\nfine 1\nskip zero 0\nfine 2\nfailed zero 0\n");
    Ok(())
}

/// What goes wrong in a copy of the program's text written in more than once says where its text
/// is, in a dev and a release build: an `assert` in a source's second copy, one in a `with` block
/// written in for each member of a union, one in a generic function's copy for its second type, and
/// one in a source's `except:` cleanup, which is written in for each way the block fails. Before,
/// the union's and the generic's pointed past the end of the file.
#[test]
fn a_failure_in_a_copy_written_in_says_where_its_text_is() -> std::io::Result<()> {
    if !ready() {
        return Ok(());
    }
    for (name, source, printed, line) in [
        ("copy_assert_source", COPY_ASSERT_SOURCE, "", ":11:12"),
        ("copy_assert_union", COPY_ASSERT_UNION, "lite\n", ":15:16"),
        ("copy_assert_generic", COPY_ASSERT_GENERIC, "front\n", ":18:16"),
        ("copy_assert_cleanup", COPY_ASSERT_CLEANUP, "1\n", ":6:16"),
    ] {
        let dir = folder(name)?;
        let program = dir.join(format!("{name}.fen"));
        std::fs::write(&program, source)?;
        let executable = dir.join(name);
        for how in [&[][..], &["--release"][..]] {
            let args: Vec<String> = ["build"]
                .into_iter()
                .chain(how.iter().copied())
                .map(str::to_owned)
                .chain([program.to_string_lossy().into_owned(), "-o".to_owned()])
                .chain([executable.to_string_lossy().into_owned()])
                .collect();
            let args: Vec<&str> = args.iter().map(String::as_str).collect();
            let built = fennec(&args, &dir)?;
            assert!(built.status.success(), "{name} {how:?}: {}", String::from_utf8_lossy(&built.stderr));
            let ran = Command::new(&executable).output_within()?;
            let (out, err) = (String::from_utf8_lossy(&ran.stdout), String::from_utf8_lossy(&ran.stderr));
            assert_eq!(out, printed, "{name} {how:?}: {err}");
            let at = format!("{name}.fen{line}");
            assert!(err.contains("this assertion failed") && err.contains(&at), "{name} {how:?}: {err}");
            assert_eq!(ran.status.code(), Some(1), "{name} {how:?}");
        }
        std::fs::remove_dir_all(&dir)?;
    }
    Ok(())
}

const COPY_ASSERT_CLEANUP: &str = r"error Oops:
    code: int

def guarded(code: int) -> with int:
    lend code except:
        assert code < 3

def risky(code: int) -> int fails Oops:
    if code > 1:
        fail Oops(code=code)
    return code

def run(code: int) -> int fails Oops:
    with guarded(code) as got:
        if got == 5:
            fail Oops(code=got)
        kept = risky(got)?
        return kept
    return 0

def main(stdout: Stdout):
    stdout.print(run(1)?)
    stdout.print(run(5)?)
";

const COPY_ASSERT_SOURCE: &str = r#"struct Door:
    name: str

struct Gate:
    width: int

def narrowed(thing: Door | Gate) -> with str:
    mut said = "gate"
    if thing is Door:
        said = thing.name
    assert said != "gate"
    lend said

def counted() -> str:
    mut seen = ""
    with narrowed(Door(name="front")) as got:
        seen = got
    with narrowed(Gate(width=2)) as got:
        seen = seen + " " + got
    return seen

def main(stdout: Stdout):
    stdout.print(counted())
"#;

const COPY_ASSERT_UNION: &str = r#"struct Lite:
    name: str

    def opened(self) -> with str:
        lend "lite"

struct Pg:
    port: int

    def opened(self) -> with str:
        lend "pg"

def run(store: Lite | Pg) -> str:
    with store.opened() as got:
        assert got != "pg"
        return got

def main(stdout: Stdout):
    stdout.print(run(Lite(name="a")))
    stdout.print(run(Pg(port=1)))
"#;

const COPY_ASSERT_GENERIC: &str = r#"interface Opener:
    def opened(self) -> with str

struct Front:
    name: str

    def opened(self) -> with str:
        lend "front"

struct Back:
    width: int

    def opened(self) -> with str:
        lend "back"

def run[T: Opener](held: T) -> str:
    with held.opened() as got:
        assert got == "front"
        return got

def main(stdout: Stdout):
    stdout.print(run(Front(name="a")))
    stdout.print(run(Back(width=1)))
"#;

/// A function that can't fail, given where one that `fails E` goes, runs as itself: through a
/// generic whose `E` is then nothing, whose `?` and `except` have nothing to leave with or take,
/// through a named error's parameter and a field, and with `E` bound by `Worded`. One that does
/// fail, given beside it, still fails as it says. What it prints is what the reference evaluator
/// prints (`a_function_that_cant_fail_runs_where_one_that_fails_goes`).
#[test]
fn a_function_that_cant_fail_runs_where_one_that_fails_goes() -> std::io::Result<()> {
    if !ready() {
        return Ok(());
    }
    let printed = printed_by("no_fail_fits_fails", include_str!("../fixtures/no_fail_fits_fails.fen"))?;
    assert_eq!(printed, include_str!("../fixtures/no_fail_fits_fails.out"));
    Ok(())
}

/// On a failure that's a union, `case Shut.Stuck(...)` in a `match` on what `else as` names says
/// which error's case, and a later case holds what the earlier cases left: a `Shut` once `Late` is
/// taken.
#[test]
fn a_case_names_a_unions_error_and_later_cases_hold_what_is_left() -> std::io::Result<()> {
    if !ready() {
        return Ok(());
    }
    let printed = printed_by(
        "union_cases",
        r#"error Shut:
    Stuck(name: str)
    Jammed

    def said(self) -> str:
        match self:
            case .Stuck(name):
                return f"stuck {name}"
            case .Jammed:
                return "jammed"

error Late:
    waited: int

def run(n: int) fails Shut | Late:
    if n == 0: fail Shut.Stuck(name="door")
    if n == 1: fail Late(waited=1)
    if n == 2: fail Shut.Jammed

def main(stdout: Stdout):
    for n in [0, 1, 2, 3]:
        _ = run(n) except why:
            case Late(waited=_):
                stdout.print("late")
                continue
            case Shut.Stuck(name=name):
                stdout.print("named", name)
                continue
            case _:
                error = why
                stdout.print(error.said())
                continue
        stdout.print("went through")
"#,
    )?;
    assert_eq!(printed, "named door\nlate\njammed\nwent through\n");
    Ok(())
}

/// `_ = f() except why:` keeps nothing, so its block needn't give a value: it runs where the call
/// fails, and the value is dropped where it doesn't, inside another such block too (#2923).
#[test]
fn an_except_on_a_value_given_to_underscore_needs_no_value() -> std::io::Result<()> {
    if !ready() {
        return Ok(());
    }
    let printed = printed_by(
        "discarded_except",
        r#"error Shut:
    pass

def counted(n: int) -> int fails Shut:
    if n > 2:
        fail Shut()
    return n

def main(stdout: Stdout):
    _ = counted(3) except why:
        stdout.print("failed", why)
    _ = counted(1) except why:
        stdout.print("not reached", why)
    _ = counted(4) except why:
        stdout.print("outer", why)
        _ = counted(5) except inner:
            stdout.print("inner", inner)
    stdout.print("done")
"#,
    )?;
    assert_eq!(printed, "failed Shut()\nouter Shut()\ninner Shut()\ndone\n");
    Ok(())
}

/// A key a dict of blocks doesn't have fails as pinned.
#[test]
fn a_missing_key_in_a_dict_of_lists_fails_as_pinned() -> std::io::Result<()> {
    if !ready() {
        return Ok(());
    }
    same_as_pinned(
        "missing_list",
        "def main(stdout: Stdout):
    held = {\"a\": [1]}
    stdout.print(held[\"b\"])
",
    )
}

/// A generator held in a name fails through its loop as what it fails with, in a function that fails
/// with a union of errors: what it fails with goes with it in its type, so the loop reads its
/// failure as that, in a loop, a list comprehension, `list`, `zip`, a generator looping over it, a
/// generic function it went through, and a list it was kept in. Before, its failure was read as the
/// union and printed as nothing, or as another error, which could read a number as text (#2086).
#[test]
fn a_named_generator_s_failure_passes_up_as_its_own_into_a_union() -> std::io::Result<()> {
    if !ready() {
        return Ok(());
    }
    prints_in_both_builds("loop_union", NAMED_GENERATOR_LOOP_UNION, "1\nShut(name=\"other\")\n")?;
    prints_in_both_builds(
        "r4b_comprehension_union",
        NAMED_GENERATOR_COMPREHENSION_UNION,
        "Shut(name=\"other\")\n",
    )?;
    prints_in_both_builds("mut_union", NAMED_GENERATOR_GIVEN_TWICE_UNION, "1\nShut(name=\"second\")\n")?;
    prints_in_both_builds("r4_wrap_leak", NAMED_GENERATOR_ZIPPED_UNION, "Shut(name=\"other\")\n")?;
    prints_in_both_builds("listed_union", NAMED_GENERATOR_LISTED_UNION, "Shut(name=\"listed\")\n")?;
    prints_in_both_builds("outer_union", GENERATOR_OVER_A_FAILING_ONE_UNION, "10\nShut(name=\"inner\")\n")?;
    prints_in_both_builds("same_union", GENERATOR_THROUGH_A_GENERIC_UNION, "1\nShut(name=\"generic\")\n")?;
    prints_in_both_builds("held_union", GENERATORS_KEPT_IN_A_LIST_UNION, "1\nShut(name=\"held\")\n")?;
    prints_in_both_builds("joined_union", GENERATORS_JOINED_UNION, "n0, n1, n2\nShut(name=\"joined\")\n")?;
    Ok(())
}

const NAMED_GENERATOR_LOOP_UNION: &str = r#"error Shut:
    name: str

error Wrapped:
    why: str

def other(name: str) -> Iterator[int] fails Shut:
    yield 1
    fail Shut(name=name)

def run(stdout: Stdout) fails Shut | Wrapped:
    kept = other("other")?
    for each in kept:
        stdout.print(each)

def main(stdout: Stdout):
    run(stdout) except why:
        stdout.print(why)
"#;

const NAMED_GENERATOR_COMPREHENSION_UNION: &str = r#"error Shut:
    name: str

error Wrapped:
    why: str

def other(name: str) -> Iterator[int] fails Shut:
    yield 1
    fail Shut(name=name)

def run(stdout: Stdout) fails Shut | Wrapped:
    kept = other("other")?
    items = [each for each in kept]
    stdout.print(items)

def main(stdout: Stdout):
    run(stdout) except why:
        stdout.print(why)
"#;

const NAMED_GENERATOR_GIVEN_TWICE_UNION: &str = r#"error Shut:
    name: str

error Wrapped:
    why: str

def other(name: str) -> Iterator[int] fails Shut:
    yield 1
    fail Shut(name=name)

def run(stdout: Stdout) fails Shut | Wrapped:
    mut kept = other("first")?
    kept = other("second")?
    for each in kept:
        stdout.print(each)

def main(stdout: Stdout):
    run(stdout) except why:
        stdout.print(why)
"#;

const NAMED_GENERATOR_ZIPPED_UNION: &str = r#"error Shut:
    name: str

error Wrapped:
    why: str

def other(name: str) -> Iterator[int] fails Shut:
    yield 1
    fail Shut(name=name)

def made(name: str) -> Iterator[int] fails Shut:
    yield 10
    yield 20

def run(stdout: Stdout) fails Shut | Wrapped:
    kept = other("other")?
    for step, item in zip(made("made")? from Wrapped(why="zip"), [each for each in kept]):
        stdout.print(step, item)

def main(stdout: Stdout):
    run(stdout) except why:
        stdout.print(why)
"#;

const NAMED_GENERATOR_LISTED_UNION: &str = r#"error Shut:
    name: str

error Wrapped:
    why: str

def other(name: str) -> Iterator[int] fails Shut:
    yield 1
    fail Shut(name=name)

def run(stdout: Stdout) fails Shut | Wrapped:
    kept = other("listed")?
    stdout.print(list(kept))

def main(stdout: Stdout):
    run(stdout) except why:
        stdout.print(why)
"#;

const GENERATOR_OVER_A_FAILING_ONE_UNION: &str = r#"error Shut:
    name: str

error Wrapped:
    why: str

def other(name: str) -> Iterator[int] fails Shut:
    yield 1
    fail Shut(name=name)

def outer() -> Iterator[int] fails Shut | Wrapped:
    for each in other("inner")?:
        yield each * 10

def run(stdout: Stdout) fails Shut | Wrapped:
    for each in outer()?:
        stdout.print(each)

def main(stdout: Stdout):
    run(stdout) except why:
        stdout.print(why)
"#;

const GENERATOR_THROUGH_A_GENERIC_UNION: &str = r#"error Shut:
    name: str

error Wrapped:
    why: str

def other(name: str) -> Iterator[int] fails Shut:
    yield 1
    fail Shut(name=name)

def same[T](value: T) -> T:
    return value

def run(stdout: Stdout) fails Shut | Wrapped:
    kept = same(other("generic")?)
    for each in kept:
        stdout.print(each)

def main(stdout: Stdout):
    run(stdout) except why:
        stdout.print(why)
"#;

const GENERATORS_JOINED_UNION: &str = r#"error Shut:
    name: str

error Wrapped:
    why: str

def other(name: str) -> Iterator[int] fails Shut:
    yield 1
    fail Shut(name=name)

def shown(n: int) -> str fails Wrapped:
    if n > 2:
        fail Wrapped(why=f"n{n}")
    return f"n{n}"

def run(stdout: Stdout) fails Shut | Wrapped:
    stdout.print(", ".join(shown(n)? for n in [0, 1, 2]))
    joined = ", ".join(f"{each}" for each in other("joined")?)
    stdout.print(joined)

def main(stdout: Stdout):
    run(stdout) except why:
        stdout.print(why)
"#;

const GENERATORS_KEPT_IN_A_LIST_UNION: &str = r#"error Shut:
    name: str

error Wrapped:
    why: str

def other(name: str) -> Iterator[int] fails Shut:
    yield 1
    fail Shut(name=name)

def run(stdout: Stdout) fails Shut | Wrapped:
    held = [other("held")?]
    for kept in held:
        for each in kept:
            stdout.print(each)

def main(stdout: Stdout):
    run(stdout) except why:
        stdout.print(why)
"#;

/// A generator kept for later fails as what it loops over, held generators included, and its
/// `?`s do. Kept in a list, it's lifted into a function of its own, which on main was lowered as
/// one that can't fail, so its failure stopped the program (#2097's review). It passes that
/// failure up, over held generators, over a named one and with a `?` inside, in both builds.
/// `except` on a generic `def` given one handles only the `def`'s own failure.
#[test]
fn a_kept_generator_lifted_passes_up_what_it_fails_with() -> std::io::Result<()> {
    if !ready() {
        return Ok(());
    }
    prints_in_both_builds("kept_generator_lifted", KEPT_GENERATOR_LIFTED, KEPT_GENERATOR_LIFTED_PRINTS)
}

const KEPT_GENERATOR_LIFTED: &str = r#"# A generator kept for later fails as what it loops over and its `?`s do, and kept in a list, so
# it's a function of its own, it passes that failure up where it's asked for an item. `except` on
# a generic `def`'s call given one handles only the `def`'s own failure.

error Shut:
    name: str

error Bad:
    why: str

def first(name: str) -> Iterator[int] fails Shut:
    yield 1
    fail Shut(name=name)

def shown(at: int) -> int fails Bad:
    if at > 1:
        fail Bad(why=f"at {at}")
    return at

def checked[T](value: T, text: str) -> T fails Bad:
    if text == "":
        fail Bad(why="empty")
    return value

def over_held(stdout: Stdout) fails Shut:
    held = [first("a")?, first("b")?]
    kept = [(sum(gen) for gen in held)]
    stdout.print("made")
    for total in kept[0]:
        stdout.print("total", total)

def over_named(stdout: Stdout) fails Shut:
    named = first("c")?
    kept = [(each * 10 for each in named)]
    for total in kept[0]:
        stdout.print("total", total)

def with_try(stdout: Stdout) fails Bad:
    kept = [(shown(at)? for at in range(3))]
    for each in kept[0]:
        stdout.print("shown", each)

def through_def(stdout: Stdout, text: str) fails Shut:
    kept = checked(first("d")?, text) except why:
        stdout.print("checked failed", why)
        return
    stdout.print("sum", sum(kept))

def main(stdout: Stdout):
    over_held(stdout) except why:
        stdout.print("failed", why)
    over_named(stdout) except why:
        stdout.print("failed", why)
    with_try(stdout) except why:
        stdout.print("failed", why)
    through_def(stdout, "") except why:
        stdout.print("failed", why)
    through_def(stdout, "x") except why:
        stdout.print("failed", why)
"#;

const KEPT_GENERATOR_LIFTED_PRINTS: &str = r#"made
failed Shut(name="a")
total 10
failed Shut(name="c")
shown 0
shown 1
failed Bad(why="at 2")
checked failed Bad(why="empty")
failed Shut(name="d")
"#;

/// A `sum`, `list`, `max`, `sorted`, `any` or comprehension of a generator that fails partway,
/// inside a statement, passes the failure up before the rest of the statement runs (#2098). On main
/// the generator, copied in, held its failure and the statement went on before failing: it printed
/// `the sum is 2` and called what came after the consumer, wrote a `ref` field and a locked one
/// after the lock was rolled back, ran `max` on an empty list, and a generator yielding the sum
/// yielded `2` and went on, never failing.
#[test]
fn a_consumer_of_a_failing_generator_fails_before_its_statement_goes_on() -> std::io::Result<()> {
    if !ready() {
        return Ok(());
    }
    prints_in_both_builds("consumer_fails_first", CONSUMER_FAILS_FIRST, CONSUMER_FAILS_FIRST_PRINTS)
}

const CONSUMER_FAILS_FIRST: &str = r#"# A consumer of a generator that fails partway, inside a statement, passes the failure up before
# the rest of the statement runs: nothing is printed with a partial value, nothing written after
# it in the statement is called, nothing is yielded or written to a field, and `max` never sees an
# empty list. Each generator yields once, or never, then fails.

error Bad:
    code: int

struct Tally:
    count: int

def second(code: int) -> Iterator[int] fails Bad:
    yield 2
    fail Bad(code=code)

def nothing_then(code: int) -> Iterator[int] fails Bad:
    for each in range(0):
        yield each
    fail Bad(code=code)

def totals(code: int) -> Iterator[int] fails Bad:
    yield sum(second(code)?)
    yield 7

def noisy(stdout: Stdout, said: str) -> int:
    stdout.print("noisy", said)
    return 1

def pair(left: int, right: int) -> int:
    return left + right

def opened(stdout: Stdout) -> with Tally:
    stdout.print("opening")
    lend Tally(count=1) except:
        stdout.print("cleaning up")
    stdout.print("closing")

def summed(stdout: Stdout) fails Bad:
    stdout.print("the sum is", sum(second(41)?))

def listed(stdout: Stdout) fails Bad:
    stdout.print("the list is", list(second(42)?))

def doubled(stdout: Stdout) fails Bad:
    stdout.print("the doubles are", [each * 2 for each in second(43)?])

def written_in(stdout: Stdout) fails Bad:
    stdout.print("the sum is", sum(each for each in second(44)?))

def in_a_list(stdout: Stdout) fails Bad:
    shown = [sum(second(45)?), noisy(stdout, "in a list")]
    stdout.print("listed", shown)

def an_argument(stdout: Stdout) fails Bad:
    stdout.print("called", pair(left=max(second(46)?), right=noisy(stdout, "an argument")))

def formatted(stdout: Stdout) fails Bad:
    stdout.print(f"formatted {any(each > 5 for each in second(47)?)}")

def in_order(stdout: Stdout) fails Bad:
    stdout.print("sorted", sorted(second(48)?), noisy(stdout, "after sorted"))

def in_a_with(stdout: Stdout) fails Bad:
    with opened(stdout) as tally:
        stdout.print("in the block", sum(second(49)?) + tally.count)

def returned(stdout: Stdout) -> int fails Bad:
    with opened(stdout) as tally:
        return sum(second(50)?) + tally.count

def yielded(stdout: Stdout) fails Bad:
    made = totals(51)?
    for total in made:
        stdout.print("total", total)

def counted(ref tally: Tally) fails Bad:
    tally.count = sum(second(52)?)

def locked(tally: shared Tally) fails Bad:
    lock tally as ref held:
        held.count = sum(second(53)?)

def biggest(stdout: Stdout) fails Bad:
    stdout.print("the max is", max(nothing_then(54)?))

def show(stdout: Stdout, run: (Stdout) -> nothing fails Bad):
    run(stdout) except why:
        stdout.print("failed", why)

def main(stdout: Stdout):
    show(stdout, summed)
    show(stdout, listed)
    show(stdout, doubled)
    show(stdout, written_in)
    show(stdout, in_a_list)
    show(stdout, an_argument)
    show(stdout, formatted)
    show(stdout, in_order)
    show(stdout, in_a_with)
    show(stdout, yielded)
    mut tally = Tally(count=0)
    counted(ref tally) except why:
        stdout.print("failed", why)
    stdout.print("counted", tally.count)
    shared kept = Tally(count=0)
    locked(kept) except why:
        stdout.print("failed", why)
    lock kept as held:
        stdout.print("locked", held.count)
    show(stdout, biggest)
    got = returned(stdout) except why:
        stdout.print("failed", why)
        return
    stdout.print("got", got)
"#;

const CONSUMER_FAILS_FIRST_PRINTS: &str = "failed Bad(code=41)\nfailed Bad(code=42)\nfailed Bad(code=43)\nfailed Bad(code=44)\nfailed Bad(code=45)\nfailed Bad(code=46)\nfailed Bad(code=47)\nfailed Bad(code=48)\nopening\ncleaning up\nfailed Bad(code=49)\nfailed Bad(code=51)\nfailed Bad(code=52)\ncounted 0\nfailed Bad(code=53)\nlocked 0\nfailed Bad(code=54)\nopening\ncleaning up\nfailed Bad(code=50)\n";

#[test]
fn generators_that_fail_match_what_was_pinned() -> std::io::Result<()> {
    if !ready() {
        return Ok(());
    }
    same_as_pinned(
        "failing_generators",
        r#"error TooBig:
    at: int

error Named:
    who: str

def checked(limit: int) -> Iterator[int] fails TooBig:
    for n in range(5):
        if n >= limit: fail TooBig(at=n)
        yield n

def named(limit: int) -> Iterator[str] fails Named:
    for n in range(5):
        if n >= limit: fail Named(who=f"a long name for number {n} in a block")
        yield str(n)

def either(limit: int) -> Iterator[int] fails Named | TooBig:
    if limit == 0: fail Named(who="none")
    for n in range(limit):
        if n == 2: fail TooBig(at=n)
        yield n

def total(limit: int) -> int fails TooBig:
    return sum(n for n in checked(limit)?)

def joined(limit: int) -> str fails Named:
    mut out = ""
    for word in named(limit)?:
        out = out + word
    return out

def looped(limit: int) -> int fails Named | TooBig:
    mut count = 0
    for n in either(limit)?:
        count = count + n + 1
    return count

## What `run` gave, or what it failed with.
def said[T, E](run: () -> T fails E) -> str:
    value = run() except why:
        return f"{why}"
    return f"{value}"

def total_or_why(limit: int, stdout: Stdout):
    found = total(limit) except why:
        stdout.print("too big", why.at)
        return
    stdout.print(found)

def joined_or_who(limit: int, stdout: Stdout):
    text = joined(limit) except why:
        stdout.print(why.who)
        return
    stdout.print(text)

def main(stdout: Stdout):
    stdout.print(said(() => total(9)?), said(() => total(2)?))
    total_or_why(2, stdout)
    stdout.print(said(() => joined(3)?), said(() => joined(9)?))
    joined_or_who(1, stdout)
    for limit in [0, 1, 2, 3]:
        stdout.print(limit, said(() => looped(limit)?))
"#,
    )
}

/// A loop's generator wraps what it fails with in the loop's `? from Wrap(...)`, as a call's
/// failure is wrapped, when it passes up from the loop: a cleanup failing as a `break` lets it go.
/// A generator made right inside `enumerate` or `zip` is the loop's too, let go as the loop is,
/// its cleanup's failure noted on one leaving or passing up, and one failing partway through
/// passes its failure up. Two made inside `zip` are both let go, the last first, the second's
/// failure noted on the first's, and what `zip` reads runs in the order written. Each holds
/// inside a `with` block. Before, the first stopped the build ("gives Shut where Oops | Wrapped
/// goes"), and the second ended the program, its generator let go by its last owner (#2041). One
/// made in `zip` before a `?` stays the loop's too (#2089).
#[test]
fn a_loop_wraps_its_generator_s_failure_and_owns_one_made_inside_enumerate_or_zip() -> std::io::Result<()> {
    if !ready() {
        return Ok(());
    }
    prints_in_both_builds(
        "p1_wrapped",
        GENERATOR_WRAPPED,
        "closing wrapped\nOops(code=91) [\"Shut(name=\\\"wrapped\\\")\"]\n",
    )?;
    prints_in_both_builds(
        "p2_enumerated",
        GENERATOR_ENUMERATED,
        "closing enumerated\nOops(code=91) [\"Shut(name=\\\"enumerated\\\")\"]\n",
    )?;
    prints_in_both_builds(
        "p3_wrapped_in_with",
        GENERATOR_WRAPPED_IN_WITH,
        "closing wrapped\nfailed outer\nOops(code=91) [\"Shut(name=\\\"wrapped\\\")\"]\n",
    )?;
    prints_in_both_builds(
        "p4_enumerated_in_with",
        GENERATOR_ENUMERATED_IN_WITH,
        "closing enumerated\nfailed outer\nOops(code=91) [\"Shut(name=\\\"enumerated\\\")\"]\n",
    )?;
    prints_in_both_builds(
        "p5_wrap_break",
        GENERATOR_WRAPPED_BREAK,
        "closing broken\nbroken Wrapped(why=\"the break\")\n",
    )?;
    prints_in_both_builds("p6_zip", GENERATOR_ZIPPED, "closing zipped\nzipped Shut(name=\"zipped\") []\n")?;
    prints_in_both_builds(
        "r1_zip_two",
        GENERATORS_ZIPPED_BOTH,
        "closing second\nclosing first\nShut(name=\"second\") [\"Shut(name=\\\"first\\\")\"]\n",
    )?;
    prints_in_both_builds("r2_order", GENERATOR_ZIPPED_IN_ORDER, "first\nsecond\nfirst second\n")?;
    prints_in_both_builds(
        "r3_order_in_with",
        GENERATOR_ZIPPED_IN_ORDER_IN_WITH,
        "first\nchecked second\nsecond\nfirst second\nclosed outer\n",
    )?;
    prints_in_both_builds(
        "r5_zip_second_fails",
        GENERATOR_ZIPPED_SECOND_FAILS,
        "a 1\nfailed Shut(name=\"mid\")\n",
    )?;
    prints_in_both_builds(
        "r6_zip_first_fails",
        GENERATOR_ZIPPED_FIRST_FAILS,
        "a 1\nfailed Shut(name=\"mid\")\n",
    )?;
    prints_in_both_builds(
        "r7_enumerate_fails",
        GENERATOR_ENUMERATED_FAILS,
        "0 1\nfailed Shut(name=\"mid\")\n",
    )?;
    prints_in_both_builds(
        "s2_first_fails_second_parked",
        GENERATOR_ZIPPED_FIRST_FAILS_SECOND_PARKED,
        "1 1\nclosing second\nShut(name=\"first\") [\"Shut(name=\\\"second\\\")\"]\n",
    )?;
    prints_in_both_builds(
        "s3_from_in_with",
        GENERATOR_ENUMERATED_WRAPPED_IN_WITH,
        "closing enumerated\nfailed outer\nOops(code=91) [\"Shut(name=\\\"enumerated\\\")\"]\n",
    )?;
    // A generator's whole-argument `?` stays the loop's when what comes after it in `zip` has a `?`
    // to work out first: it's made after, and its own arguments are worked out before, in the
    // order written. Before, it was named first and refused with an internal error (#2089).
    let named_first = GENERATOR_ZIPPED_AFTER_A_TRY.replace("NAME", "\"zipped\"");
    prints_in_both_builds(
        "t1_named_first",
        &named_first,
        "loading\nclosing zipped\nfailed outer\nOops(code=92) [\"Shut(name=\\\"zipped\\\")\"]\n",
    )?;
    let named_by_a_call = GENERATOR_ZIPPED_AFTER_A_TRY.replace("NAME", "named(\"zipped\", stdout)");
    prints_in_both_builds(
        "t3_argument_first",
        &named_by_a_call,
        "naming\nloading\nclosing zipped\nfailed outer\nOops(code=92) [\"Shut(name=\\\"zipped\\\")\"]\n",
    )?;
    Ok(())
}

const GENERATOR_ZIPPED_AFTER_A_TRY: &str = r#"error Oops:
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

def stuck(name: str, stdout: Stdout) -> with Door fails Shut:
    door = Door(name=name)
    lend door
    stdout.print("closing", name)
    fail Shut(name=name)

def held_stuck(name: str, stdout: Stdout) -> Iterator[int] fails Shut:
    with stuck(name, stdout)? as door:
        yield 1
        yield 2

def named(name: str, stdout: Stdout) -> str:
    stdout.print("naming")
    return name

def load(stdout: Stdout) -> list[str] fails Shut:
    stdout.print("loading")
    return ["a", "b"]

def words(items: list[str]) -> Iterator[str]:
    for item in items:
        yield item

def zipped(stdout: Stdout) fails Oops | Shut:
    with opened("outer", stdout) as door:
        for step, word in zip(held_stuck(NAME, stdout)?, words(load(stdout)?)):
            fail Oops(code=90 + step + len(word))

def main(stdout: Stdout):
    zipped(stdout) except why:
        stdout.print(why, why.notes())
"#;

const GENERATORS_ZIPPED_BOTH: &str = r#"error Shut:
    name: str

struct Door:
    name: str

def stuck(name: str, stdout: Stdout) -> with Door fails Shut:
    door = Door(name=name)
    lend door
    stdout.print("closing", name)
    fail Shut(name=name)

def held_stuck(name: str, stdout: Stdout) -> Iterator[int] fails Shut:
    with stuck(name, stdout)? as door:
        yield 1
        yield 2

def zipped(stdout: Stdout) -> int fails Shut:
    for left, right in zip(held_stuck("first", stdout)?, held_stuck("second", stdout)?):
        break
    return 0

def main(stdout: Stdout):
    got = zipped(stdout) except why:
        stdout.print(why, why.notes())
        return
    stdout.print(got)
"#;

const GENERATOR_ZIPPED_IN_ORDER: &str = r#"def noisy(word: str, stdout: Stdout) -> list[str]:
    stdout.print(word)
    return [word]

def counted(words: list[str]) -> Iterator[str]:
    for word in words:
        yield word

def main(stdout: Stdout):
    for first, second in zip(noisy("first", stdout), counted(noisy("second", stdout))):
        stdout.print(first, second)
"#;

const GENERATOR_ZIPPED_IN_ORDER_IN_WITH: &str = r#"error Oops:
    code: int

struct Door:
    name: str

def opened(name: str, stdout: Stdout) -> with Door:
    lend Door(name=name) except:
        stdout.print("failed", name)
    stdout.print("closed", name)

def noisy(word: str, stdout: Stdout) -> list[str]:
    stdout.print(word)
    return [word]

def checked(word: str, stdout: Stdout) -> str fails Oops:
    stdout.print("checked", word)
    if word == "":
        fail Oops(code=1)
    return word

def run(stdout: Stdout) fails Oops:
    with opened("outer", stdout) as door:
        for first, second in zip(noisy("first", stdout), noisy(checked("second", stdout)?, stdout)):
            stdout.print(first, second)

def main(stdout: Stdout):
    run(stdout) except why:
        stdout.print(why)
"#;

const GENERATOR_ZIPPED_SECOND_FAILS: &str = r#"error Shut:
    name: str

def breaking(name: str) -> Iterator[int] fails Shut:
    yield 1
    fail Shut(name=name)

def run(stdout: Stdout) fails Shut:
    for word, step in zip(["a", "b", "c"], breaking("mid")?):
        stdout.print(word, step)
    stdout.print("after")

def main(stdout: Stdout):
    run(stdout) except why:
        stdout.print("failed", why)
"#;

/// A generator that an `if`, an `else` or a `match` picks in the loop's own `enumerate` or `zip` is
/// the loop's, as one made there with a call is: its failure passes up, and it's let go of as the
/// loop is left. After what `zip` read first, the failure was lost and the loop ended as if done,
/// what a generator held was let go of only as the function ended, and the rest stopped the build.
#[test]
fn a_generator_picked_in_enumerate_or_zip_is_the_loops() -> std::io::Result<()> {
    prints_in_both_builds(
        "generator_picked",
        GENERATOR_PICKED,
        "a 0\nfailed Shut(name=\"a\")\nb 0\nb 1\nfailed Shut(name=\"b\")\nb 0\nb 1\nfailed Shut(name=\"b\")\n\
         d 0\nlet go d\nleft\nd 0\nlet go d\nleft\n",
    )
}

const GENERATOR_PICKED: &str = r#"error Shut:
    name: str

def held(name: str, stdout: Stdout) -> with str:
    lend name
    stdout.print("let go", name)

def breaking(name: str, last: int) -> Iterator[str] fails Shut:
    for n in range(last):
        yield f"{name} {n}"
    fail Shut(name=name)

def fine(name: str, stdout: Stdout) -> Iterator[str]:
    with held(name, stdout) as kept:
        for n in range(9):
            yield f"{kept} {n}"

def maybe(name: str, stdout: Stdout) -> Iterator[str]?:
    return fine(name, stdout) if name == "c" else None

def second(first: bool, stdout: Stdout) fails Shut:
    for _, line in zip([1, 2, 3], breaking("a", 1)? if first else breaking("b", 2)?):
        stdout.print(line)
    stdout.print("lost")

def numbered(name: str, stdout: Stdout) fails Shut:
    for _, line in enumerate(breaking("a", 1)? if name == "a" else breaking("b", 2)?):
        stdout.print(line)
    stdout.print("lost")

def left(stdout: Stdout):
    for line, _ in zip(maybe("d", stdout) else fine("d", stdout), [1, 2]):
        stdout.print(line)
        break
    stdout.print("left")
    for _, line in enumerate(fine("c", stdout) if len("ab") == 1 else fine("d", stdout)):
        stdout.print(line)
        break
    stdout.print("left")

def main(stdout: Stdout):
    for first in [True, False]:
        second(first, stdout) except why:
            stdout.print("failed", why)
    numbered("b", stdout) except why:
        stdout.print("failed", why)
    left(stdout)
"#;

const GENERATOR_ZIPPED_FIRST_FAILS: &str = r#"error Shut:
    name: str

def breaking(name: str) -> Iterator[int] fails Shut:
    yield 1
    fail Shut(name=name)

def run(stdout: Stdout) fails Shut:
    for step, word in zip(breaking("mid")?, ["a", "b", "c"]):
        stdout.print(word, step)
    stdout.print("after")

def main(stdout: Stdout):
    run(stdout) except why:
        stdout.print("failed", why)
"#;

const GENERATOR_ENUMERATED_FAILS: &str = r#"error Shut:
    name: str

def breaking(name: str) -> Iterator[int] fails Shut:
    yield 1
    fail Shut(name=name)

def run(stdout: Stdout) fails Shut:
    for word, step in enumerate(breaking("mid")?):
        stdout.print(word, step)
    stdout.print("after")

def main(stdout: Stdout):
    run(stdout) except why:
        stdout.print("failed", why)
"#;

const GENERATOR_ZIPPED_FIRST_FAILS_SECOND_PARKED: &str = r#"error Shut:
    name: str

struct Door:
    name: str

def stuck(name: str, stdout: Stdout) -> with Door fails Shut:
    door = Door(name=name)
    lend door
    stdout.print("closing", name)
    fail Shut(name=name)

def held_stuck(name: str, stdout: Stdout) -> Iterator[int] fails Shut:
    with stuck(name, stdout)? as door:
        yield 1
        yield 2

def breaking(name: str) -> Iterator[int] fails Shut:
    yield 1
    fail Shut(name=name)

def run(stdout: Stdout) fails Shut:
    for step, other in zip(breaking("first")?, held_stuck("second", stdout)?):
        stdout.print(step, other)

def main(stdout: Stdout):
    run(stdout) except why:
        stdout.print(why, why.notes())
"#;

const GENERATOR_ENUMERATED_WRAPPED_IN_WITH: &str = r#"error Oops:
    code: int

error Wrapped:
    why: str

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

def enumerated(stdout: Stdout) fails Oops | Wrapped:
    with opened("outer", stdout) as door:
        for at, step in enumerate(held_stuck("enumerated", stdout)? from Wrapped(why="the loop")):
            fail Oops(code=90 + step + at)

def main(stdout: Stdout):
    enumerated(stdout) except why:
        stdout.print(why, why.notes())
"#;

const GENERATOR_WRAPPED: &str = r#"error Oops:
    code: int

error Wrapped:
    why: str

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

def wrapped(stdout: Stdout) fails Oops | Wrapped:
    for step in held_stuck("wrapped", stdout)? from Wrapped(why="the loop"):
        fail Oops(code=90 + step)

def main(stdout: Stdout):
    wrapped(stdout) except why:
        stdout.print(why, why.notes())
"#;

const GENERATOR_ENUMERATED: &str = r#"error Oops:
    code: int

error Wrapped:
    why: str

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

def enumerated(stdout: Stdout) fails Oops | Shut:
    for at, step in enumerate(held_stuck("enumerated", stdout)?):
        fail Oops(code=90 + step + at)

def main(stdout: Stdout):
    enumerated(stdout) except why:
        stdout.print(why, why.notes())
"#;

const GENERATOR_WRAPPED_IN_WITH: &str = r#"error Oops:
    code: int

error Wrapped:
    why: str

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

def wrapped(stdout: Stdout) fails Oops | Wrapped:
    with opened("outer", stdout) as door:
        for step in held_stuck("wrapped", stdout)? from Wrapped(why="the loop"):
            fail Oops(code=90 + step)

def main(stdout: Stdout):
    wrapped(stdout) except why:
        stdout.print(why, why.notes())
"#;

const GENERATOR_ENUMERATED_IN_WITH: &str = r#"error Oops:
    code: int

error Wrapped:
    why: str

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

def enumerated(stdout: Stdout) fails Oops | Shut:
    with opened("outer", stdout) as door:
        for at, step in enumerate(held_stuck("enumerated", stdout)?):
            fail Oops(code=90 + step + at)

def main(stdout: Stdout):
    enumerated(stdout) except why:
        stdout.print(why, why.notes())
"#;

const GENERATOR_WRAPPED_BREAK: &str = r#"error Shut:
    name: str

error Wrapped:
    why: str

struct Door:
    name: str

def stuck(name: str, stdout: Stdout) -> with Door fails Shut:
    door = Door(name=name)
    lend door
    stdout.print("closing", name)
    fail Shut(name=name)

def held_stuck(name: str, stdout: Stdout) -> Iterator[int] fails Shut:
    with stuck(name, stdout)? as door:
        yield 1
        yield 2

def broken(stdout: Stdout) -> int fails Wrapped:
    for step in held_stuck("broken", stdout)? from Wrapped(why="the break"):
        if step == 1:
            break
    return 1

def main(stdout: Stdout):
    got = broken(stdout) except why:
        stdout.print("broken", why)
        return
    stdout.print("broken gave", got)
"#;

const GENERATOR_ZIPPED: &str = r#"error Shut:
    name: str

struct Door:
    name: str

def stuck(name: str, stdout: Stdout) -> with Door fails Shut:
    door = Door(name=name)
    lend door
    stdout.print("closing", name)
    fail Shut(name=name)

def held_stuck(name: str, stdout: Stdout) -> Iterator[int] fails Shut:
    with stuck(name, stdout)? as door:
        yield 1
        yield 2

def zipped(stdout: Stdout) -> int fails Shut:
    mut total = 0
    for step, word in zip(held_stuck("zipped", stdout)?, ["a", "b", "c"]):
        total += step + len(word)
        if step == 1:
            break
    return total

def main(stdout: Stdout):
    got = zipped(stdout) except why:
        stdout.print("zipped", why, why.notes())
        return
    stdout.print("zipped gave", got)
"#;

/// A generator that can fail, taken out of its call by `?` for a loop, goes when the loop does,
/// as one that can't fail does, closing what it holds then and not when the function ends.
#[test]
fn a_failing_generator_for_a_loop_closes_when_the_loop_ends() -> std::io::Result<()> {
    if !ready() {
        return Ok(());
    }
    let printed = printed_by(
        "failing_generator_closed",
        r#"error Boom:
    pass

struct Door:
    name: str

def opened(name: str, stdout: Stdout) -> with Door:
    door = Door(name=name)
    lend door
    stdout.print("closed", name)

def plain(stdout: Stdout) -> Iterator[int]:
    with opened("plain", stdout) as door:
        yield 1
        yield 2

def failing(stdout: Stdout, bad: bool) -> Iterator[int] fails Boom:
    if bad:
        fail Boom()
    with opened("failing", stdout) as door:
        yield 1
        yield 2

def main(stdout: Stdout) fails Boom:
    for n in plain(stdout):
        break
    stdout.print("after plain")
    for n in failing(stdout, bad=False)?:
        break
    stdout.print("after failing")
"#,
    )?;
    assert_eq!(printed, "closed plain\nafter plain\nclosed failing\nafter failing\n");
    Ok(())
}

/// A value read in an `else` block a failure runs is kept for it, though the call that fails reads
/// it last on the way that doesn't, and one read only in the `else` is kept until the call.
#[test]
fn a_value_read_where_a_failure_goes_is_kept_for_it() -> std::io::Result<()> {
    if !ready() {
        return Ok(());
    }
    read_until_its_last_use(
        "read_where_a_failure_goes",
        READ_WHERE_A_FAILURE_GOES,
        "6 0\n7 1\nnote 2 bad 8\nlabel 2\n-1 0\n",
    )
}

const READ_WHERE_A_FAILURE_GOES: &str = r#"error Bad:
    why: str

def risky(n: int) -> int fails Bad:
    if n % 3 == 2: fail Bad(why=f"bad {n}")
    return n

def main(stdout: Stdout):
    rounds = 3
    for round in range(rounds):
        note = f"note {round}"
        got = risky(len(note) + round) except why:
            stdout.print(note, why.why)
            -1
        label = f"label {round}"
        other = risky(round) except Bad():
            stdout.print(label)
            0
        stdout.print(got, other)
"#;

/// Two reads next to each other, `starts[near]` then `starts[near + 1]`, are tested together
/// for both being inside, and only when that fails is each checked on its own, in order: so the
/// first outside fails as it would alone, with the same message and trace, after what came before
/// it ran. Outside past the end on the second read and on the first, from the end with a
/// negative `near` that's inside, before the front, and after a loop has printed and appended.
#[test]
fn two_reads_next_to_each_other_fail_as_each_would_alone() -> std::io::Result<()> {
    if !ready() {
        return Ok(());
    }
    same_as_pinned("adjacent_second_outside", ADJACENT_SECOND_OUTSIDE)?;
    same_as_pinned("adjacent_first_outside", ADJACENT_FIRST_OUTSIDE)?;
    same_as_pinned("adjacent_from_the_end", ADJACENT_FROM_THE_END)?;
    same_as_pinned("adjacent_before_the_front", ADJACENT_BEFORE_THE_FRONT)?;
    same_as_pinned("adjacent_after_writes", ADJACENT_AFTER_WRITES)?;
    Ok(())
}

const ADJACENT_SECOND_OUTSIDE: &str = r"def summed(starts: list[int], upto: int, stdout: Stdout) -> int:
    mut total = 0
    for near in range(upto):
        total += starts[near] * 10 + starts[near + 1]
        stdout.print(near, total)
    return total

def main(stdout: Stdout):
    stdout.print(summed([0, 2, 4, 6], upto=5, stdout=stdout))
    return
";

const ADJACENT_FIRST_OUTSIDE: &str = r"def spans(starts: list[int], nears: list[int], stdout: Stdout) -> int:
    mut total = 0
    for near in nears:
        total += starts[near] * 10 + starts[near + 1]
        stdout.print(near, total)
    return total

def main(stdout: Stdout):
    stdout.print(spans([0, 2, 5, 9], nears=[0, 2, 4], stdout=stdout))
    return
";

const ADJACENT_FROM_THE_END: &str = r"def ends(starts: list[int], stdout: Stdout) -> int:
    mut total = 0
    for near in range(-4, 2):
        total += starts[near] * 100 + starts[near + 1]
        stdout.print(near, total)
    return total

def main(stdout: Stdout):
    stdout.print(ends([1, 2, 3, 4], stdout=stdout))
    return
";

const ADJACENT_BEFORE_THE_FRONT: &str = r"def ends(starts: list[int], stdout: Stdout) -> int:
    mut total = 0
    for near in range(-3, -7, -1):
        total += starts[near] * 100 + starts[near + 1]
        stdout.print(near, total)
    return total

def main(stdout: Stdout):
    stdout.print(ends([1, 2, 3, 4], stdout=stdout))
    return
";

const ADJACENT_AFTER_WRITES: &str = r"def filled(starts: list[int], stdout: Stdout) -> list[int]:
    mut made = list[int]()
    for near in range(len(starts)):
        made.append(starts[near] + starts[near + 1])
        stdout.print(made)
    return made

def main(stdout: Stdout):
    stdout.print(filled([5, 6, 7], stdout=stdout))
    return
";

/// What a program writes to `Stderr` goes out at once, after what it printed before, so the two read
/// in order where they're shown together, as on a terminal.
#[cfg(unix)]
#[test]
fn standard_error_comes_out_after_what_was_printed_before() -> std::io::Result<()> {
    if !ready() {
        return Ok(());
    }
    let dir = folder("stderr_in_order")?;
    let program = dir.join("warn.fen");
    std::fs::write(
        &program,
        "def main(stdout: Stdout, stderr: Stderr):
    stdout.print(\"first\")
    stderr.write_line(\"then a warning\")?
    stdout.print(\"last\")
",
    )?;
    let executable = dir.join("warn");
    let built = fennec(&["build", &program.to_string_lossy(), "-o", &executable.to_string_lossy()], &dir)?;
    assert!(built.status.success(), "{}", String::from_utf8_lossy(&built.stderr));
    // Both to one pipe, as a terminal shows them.
    let ran =
        Command::new("sh").arg("-c").arg("\"$0\" 2>&1").arg(&executable).output_before(FENNEC_DEADLINE)?;
    assert!(ran.status.success());
    assert_eq!(String::from_utf8_lossy(&ran.stdout), "first\nthen a warning\nlast\n");
    std::fs::remove_dir_all(&dir)?;
    Ok(())
}

/// A file whose block ends without it taking its path's place fails the `with`, and leaves nothing
/// behind: the end of the block is where what was written is flushed, synced and renamed, and any
/// of those failing is the block's failure. Here the path has become a folder by then.
#[test]
fn a_file_that_cant_take_its_place_fails_its_with_natively() -> std::io::Result<()> {
    if !ready() {
        return Ok(());
    }
    let dir = folder("finish-fails")?;
    let program = dir.join("program.fen");
    std::fs::write(
        &program,
        "\
## Writes a file whose path becomes a folder before the block ends, so it can't take its place.
def blocked(fs: Fs) fails IoError:
    with fs.create(\"taken.txt\")? as file:
        file.write_text(\"never seen\")?
        fs.make_dir(\"taken.txt\")?
        fs.write_text(\"taken.txt/inside.txt\", \"here first\")?

def main(fs: Fs, stdout: Stdout):
    blocked(fs) except problem:
        stdout.print(\"the block failed:\", problem.message() != \"\")
    read_text_value = fs.read_text(\"taken.txt/inside.txt\") except .NotFound() | .PermissionDenied() | .AlreadyExists() | .Other(): \"gone\"
    stdout.print(read_text_value)
    # The file written beside the path, to take its place, is gone.
    names = fs.list_dir(\".\") except .NotFound() | .PermissionDenied() | .AlreadyExists() | .Other(): []
    stdout.print(len([name for name in names if str(name).endswith(\".fennec-partial\")]))
",
    )?;
    let executable = dir.join("program");
    let path = |file: &Path| file.display().to_string();
    let built = fennec(&["build", &path(&program), "-o", &path(&executable)], &dir)?;
    assert!(built.status.success(), "{}", String::from_utf8_lossy(&built.stderr));
    let ran = Command::new(&executable).current_dir(&dir).output_within()?;
    std::fs::remove_dir_all(&dir)?;
    assert_eq!(
        String::from_utf8_lossy(&ran.stdout),
        "the block failed: True\nhere first\n0\n",
        "{}",
        String::from_utf8_lossy(&ran.stderr)
    );
    Ok(())
}

/// Chunks from a generator that can fail are hashed where the call is, in a loop of the caller's,
/// so the hash is what hashing the whole text gives, and a failure partway passes up as what it is:
/// `crypto.fen`'s functions take a generator that can't fail.
#[test]
fn chunks_from_a_generator_that_can_fail_are_hashed_where_the_call_is() -> std::io::Result<()> {
    if !ready() {
        return Ok(());
    }
    prints_in_both_builds("hash_union", HASH_FAILING_CHUNKS, "True\nTrue\nShut(name=\"pieces\")\n")
}

const HASH_FAILING_CHUNKS: &str = r#"from std.crypto import blake3, sha256_digest

error Shut:
    name: str

error Wrapped:
    why: str

def pieces(fails_after: bool) -> Iterator[str] fails Shut:
    yield "fen"
    yield "nec"
    if fails_after:
        fail Shut(name="pieces")

def run(stdout: Stdout) fails Shut | Wrapped:
    stdout.print(blake3(pieces(False)?) == blake3("fennec"))
    stdout.print(sha256_digest(pieces(False)?) == sha256_digest("fennec"))
    hashed = blake3(pieces(True)?)
    stdout.print(hashed)

def main(stdout: Stdout):
    run(stdout) except why:
        stdout.print(why)
"#;

/// A program's resident memory in KB: `ps` gives it on Unix, and `tasklist` on Windows, as
/// `"leaks.exe","1234","Console","1","12,345 K"`. No reading fails the test, so a check of it can't
/// pass by reading nothing.
fn resident_kb(id: u32) -> std::io::Result<u64> {
    let id = id.to_string();
    let said = if cfg!(windows) {
        Command::new("tasklist").args(["/FI", &format!("PID eq {id}"), "/FO", "CSV", "/NH"]).output()?
    } else {
        Command::new("ps").args(["-o", "rss=", "-p", &id]).output()?
    };
    let said = String::from_utf8_lossy(&said.stdout);
    let kb = said.trim().rsplit("\",\"").next().unwrap_or("");
    let digits: String = kb.chars().filter(char::is_ascii_digit).collect();
    let kb = digits.parse().unwrap_or(0);
    assert!(kb > 0, "no memory reading for the program: {said}");
    Ok(kb)
}

/// A round that crashes lets go of everything its functions own on the way out, as a failure
/// does: 10,000 crashing rounds, each holding a string, a list and a dict, leave the server's
/// memory where it was. A crash once left them all behind, about 1.8 KB a round.
#[test]
fn rounds_that_crash_keep_nothing_of_theirs() -> std::io::Result<()> {
    use std::io::{BufRead as _, Write as _};
    if !ready() || !crate::executables::threads_runtime_built() {
        return Ok(());
    }
    let dir = folder("crash-leaks")?;
    let program = dir.join("leaks.fen");
    std::fs::write(
        &program,
        "from std.net import NetError

def overflowed(n: int) -> int:
    big = 9223372036854775000
    return big + n * 1000

def answer(line: str) -> str:
    words = [f\"{line} {at}\" for at in range(8)]
    seen = {word: len(word) for word in words}
    said = f\"{words} {len(seen)}\"
    return f\"{overflowed(len(line))} {said}\"

def main(net: Net, stdout: Stdout) fails NetError:
    with net.listen(0)? as server:
        stdout.print(server.port)
        for conn in parallel(server):
            line = conn.read_line()? else \"\"
            conn.write(answer(line))?
",
    )?;
    let executable = dir.join("leaks");
    let mut command = crate::executables::fennec_command();
    command.args(["build", "--release", &program.to_string_lossy(), "-o", &executable.to_string_lossy()]);
    let built = command
        .env("FENNEC_HOME", &dir)
        .env_remove("FENNEC_THREADS_RUNTIME")
        .output_before(FENNEC_DEADLINE)?;
    assert!(built.status.success(), "{}", String::from_utf8_lossy(&built.stderr));
    let mut server = Running(
        Command::new(&executable)
            .env("FENNEC_THREADS", "2")
            // What it holds is measured.
            .envs(measured_asan_options())
            .stdout(std::process::Stdio::piped())
            .stderr(std::process::Stdio::null())
            .spawn()?,
    );
    let mut printed = std::io::BufReader::new(server.0.stdout.take().expect("its output"));
    let mut port = String::new();
    printed.read_line(&mut port)?;
    let port: u16 = port.trim().parse().unwrap_or(0);
    // Four at a time, so 10,000 rounds take seconds.
    let crash = |rounds: u32| -> std::io::Result<()> {
        let each = || -> std::io::Result<()> {
            for _ in 0..rounds / 4 {
                let mut stream = std::net::TcpStream::connect(("127.0.0.1", port))?;
                stream.set_read_timeout(Some(crate::executables::WALL_DEADLINE))?;
                stream.write_all(b"a line long enough to need a block of its own\n")?;
                let mut back = String::new();
                let mut reader = std::io::BufReader::new(stream);
                let read = reader.read_line(&mut back).unwrap_or(0);
                assert_eq!(read, 0, "a crashing round answered: {back}");
                // Reset, not closed. The server closes first, so a closed connection waits out
                // TIME_WAIT on the server's side, and 12,000 of them in a minute, with the other
                // tests' connections, can use up Windows' ephemeral ports: a connect that came round
                // to a port still waiting got no answer and timed out (10060, main's CI run
                // 44024631906). A reset leaves nothing waiting on either side.
                socket2::SockRef::from(reader.get_ref()).set_linger(Some(std::time::Duration::ZERO))?;
            }
            Ok(())
        };
        std::thread::scope(|scope| {
            let clients: Vec<_> = (0..4).map(|_| scope.spawn(each)).collect();
            clients.into_iter().try_for_each(|client| client.join().unwrap_or(Ok(())))
        })
    };
    let resident = || resident_kb(server.0.id());
    // What the first rounds make for good, like the runtime's pools, is there before the count.
    crash(2_000)?;
    let before = resident()?;
    crash(10_000)?;
    let after = resident()?;
    // Windows can't remove a program while it runs.
    drop(server);
    std::fs::remove_dir_all(&dir)?;
    // 10,000 leaked rounds would be about 18 MB.
    assert!(after < before + 4_096, "the server grew from {before} KB to {after} KB");
    Ok(())
}

/// A failed `assert` says both sides the same way, with no type arguments.
#[test]
fn a_failed_assert_shows_a_generic_struct_without_its_type_arguments() -> std::io::Result<()> {
    if !ready() {
        return Ok(());
    }
    let dir = folder("generic_assert")?;
    let (program, executable) = (dir.join("generic_assert.fen"), dir.join("generic_assert"));
    std::fs::write(&program, GENERIC_ASSERT)?;
    let built = fennec(&["build", &program.to_string_lossy(), "-o", &executable.to_string_lossy()], &dir)?;
    assert!(built.status.success(), "{}", String::from_utf8_lossy(&built.stderr));
    let (printed, said, code) = outcome(&Command::new(&executable).output_within()?);
    std::fs::remove_dir_all(&dir)?;
    assert_eq!((printed.as_str(), code), ("", Some(1)), "{said}");
    assert!(said.contains("the left side is Holder(item=3) and the right side is Holder(item=4)"), "{said}");
    Ok(())
}

const GENERIC_ASSERT: &str = r#"struct Holder[T]:
    item: T

def main(stdout: Stdout, args: Args):
    # No arguments are given, so this is 0, but the compiler can't know it.
    shift = len(args)
    assert Holder(item=3 + shift) == Holder(item=4)
    stdout.print("not reached")
    return
"#;

/// A failed `assert` says each side as printing shows it: a type with its own `def str` writes its
/// text, as `Duration` writes `300ms`, alone, in a list, in an optional and in a struct, and a
/// program's own type does the same. Each side showed its fields, as `Duration(nanos=300000000)`.
#[test]
fn a_failed_assert_shows_each_side_as_printing_does() -> std::io::Result<()> {
    if !ready() {
        return Ok(());
    }
    let dir = folder("assert_shown")?;
    let program = dir.join("assert_shown.fen");
    std::fs::write(&program, ASSERT_SHOWN)?;
    let tested = fennec(&["test", &program.to_string_lossy()], &dir)?;
    std::fs::remove_dir_all(&dir)?;
    let said =
        format!("{}{}", String::from_utf8_lossy(&tested.stdout), String::from_utf8_lossy(&tested.stderr));
    assert!(said.contains("0 passed, 5 failed"), "{said}");
    for sides in [
        "the left side is 300ms and the right side is 200ms",
        "the left side is [300ms, 1s] and the right side is [200ms, 1s]",
        "the left side is 300ms and the right side is None",
        "the left side is Wait(after=300ms) and the right side is Wait(after=200ms)",
        "the left side is 21C and the right side is 19C",
    ] {
        assert!(said.contains(sides), "{sides}\n{said}");
    }
    assert!(!said.contains("nanos"), "{said}");
    Ok(())
}

const ASSERT_SHOWN: &str = r#"from std.time import Duration

struct Wait:
    after: Duration

struct Celsius:
    degrees: int

    def str(self, ref out: StrWriter):
        out.write(f"{self.degrees}C")

test "a duration"():
    waited = 300ms
    assert waited == 200ms

test "durations in a list"():
    assert [300ms, 1s] == [200ms, 1s]

test "an optional duration"():
    maybe: Duration? = 300ms
    assert maybe is None

test "a duration in a struct"():
    assert Wait(after=300ms) == Wait(after=200ms)

test "a type of the program's own"():
    assert Celsius(degrees=21) == Celsius(degrees=19)
"#;

/// What the next test builds: failed asserts and a failing `main`, each holding a secret. The
/// text is put together on a line of its own, since a diagnostic shows the line it points at.
const SECRET_SHOWN: &str = r#"from std.crypto import Secret

struct Login:
    name: str
    password: Secret[str]

error Refused:
    Denied(token: Secret[str], spare: array[Secret[str], 1])

def word() -> Secret[str]:
    return Secret.of("hun" + "ter2")

def signs_in() fails Refused:
    fail .Denied(token=word(), spare=[word()])

test "the secret itself"():
    assert word() == Secret.of("other")

test "in a list"():
    assert [word()] == [Secret.of("other")]

test "in a tuple"():
    assert (1, word()) == (2, Secret.of("other"))

test "in a struct"():
    assert Login(name="a", password=word()) == Login(name="b", password=word())

def main():
    _ = Login(name="a", password=word())
    signs_in()?
"#;

/// A `Secret` stays hidden where a program says what went wrong: both sides of a failed `assert`,
/// inside a list, a tuple and a struct, and the failure that ends `main`, in an array there too.
#[test]
fn a_secret_stays_hidden_in_what_a_failure_says() -> std::io::Result<()> {
    if !ready() {
        return Ok(());
    }
    let dir = folder("secret_shown")?;
    let program = dir.join("secret_shown.fen");
    std::fs::write(&program, SECRET_SHOWN)?;
    let path = program.to_string_lossy().into_owned();
    let tested = fennec(&["test", &path], &dir)?;
    let tests_said =
        format!("{}{}", String::from_utf8_lossy(&tested.stdout), String::from_utf8_lossy(&tested.stderr));
    assert!(tests_said.contains("0 passed, 4 failed"), "{tests_said}");
    assert!(!tests_said.contains("hunter2"), "{tests_said}");
    assert_eq!(tests_said.matches("Secret(hidden)").count(), 8, "{tests_said}");
    let executable = dir.join("secret_shown");
    let built = fennec(&["build", &path, "-o", &executable.to_string_lossy()], &dir)?;
    assert!(built.status.success(), "{}", String::from_utf8_lossy(&built.stderr));
    let ran = Command::new(&executable).output_within()?;
    std::fs::remove_dir_all(&dir)?;
    let main_said = String::from_utf8_lossy(&ran.stderr).into_owned();
    assert!(
        main_said.contains("Refused.Denied(token=Secret(hidden), spare=[Secret(hidden)])"),
        "{main_said}"
    );
    assert!(!main_said.contains("hunter2"), "{main_said}");
    Ok(())
}

const HIDDEN_IN_A_WITH: &str = r#"from std.crypto import Secret

error Refused:
    Denied(token: Secret[str])
    Closed(run: () -> int)

def ward(out: Stdout) -> with int fails Refused:
    lend 1 except:
        out.print("undone")

def tried(n: int, out: Stdout) -> int fails Refused:
    with ward(out)? as held:
        if n == held: fail .Denied(token=Secret.of("hun" + "ter2"))
        if n == 2: fail .Closed(run=() => n)
        return held

def main(stdout: Stdout) fails Refused:
    for n in range(3):
        got = tried(n, stdout) except why:
            case .Denied(token): 40 + len(token.expose_secret())
            case .Closed(run): run()
        stdout.print(got)
    _ = tried(1, stdout)?
"#;

/// A failure holding a `Secret` or a function leaves a `with` whose source cleans up after it, and
/// the `Secret` stays hidden in what's said when it ends `main`.
#[test]
fn a_failure_holding_a_secret_or_a_function_leaves_a_with() -> std::io::Result<()> {
    if !ready() {
        return Ok(());
    }
    let dir = folder("hidden_in_a_with")?;
    let program = dir.join("hidden_in_a_with.fen");
    std::fs::write(&program, HIDDEN_IN_A_WITH)?;
    let executable = dir.join("hidden_in_a_with");
    let built = fennec(&["build", &program.to_string_lossy(), "-o", &executable.to_string_lossy()], &dir)?;
    assert!(built.status.success(), "{}", String::from_utf8_lossy(&built.stderr));
    let ran = Command::new(&executable).output_within()?;
    std::fs::remove_dir_all(&dir)?;
    assert_eq!(String::from_utf8_lossy(&ran.stdout), "1\nundone\n47\nundone\n2\nundone\n");
    let said = String::from_utf8_lossy(&ran.stderr).into_owned();
    assert!(said.contains("Refused.Denied(token=Secret(hidden))"), "{said}");
    assert!(!said.contains("hunter2"), "{said}");
    Ok(())
}

/// Reading a file a chunk or a line at a time fails when reading does, inside the `with` that
/// opened it, rather than ending the loop as if the file were done: a folder read as a file, and
/// a line that isn't UTF-8.
#[test]
fn file_chunks_and_lines_fail_rather_than_end_early() -> std::io::Result<()> {
    if !ready() {
        return Ok(());
    }
    let place =
        fennec_temp::Temp::at(std::env::temp_dir().join(format!("fennec-iter-fail-{}", std::process::id())));
    std::fs::create_dir_all(place.join("folder"))?;
    std::fs::write(place.join("bad.txt"), [97, 10, 255, 10, 98])?;
    std::fs::write(place.join("good.txt"), "one\ntwo\n")?;
    // In a Fennec string, a Windows path's `\` starts an escape, so each is written twice.
    let folder = place.to_string_lossy().replace('\\', "\\\\");
    let source = format!(
        "def chunked(fs: Fs, path: str) -> int fails IoError:\n    mut total = 0\n    with fs.open(path)? as file:\n        for chunk in file.chunks(4)?:\n            total += len(chunk)\n    return total\n\ndef lined(fs: Fs, path: str) -> int fails IoError:\n    mut count = 0\n    with fs.open(path)? as file:\n        for line in file.lines()?:\n            count += len(line) + 1\n    return count\n\ndef said(run: () -> int fails IoError) -> str:\n    n = run() except .NotFound() | .PermissionDenied() | .AlreadyExists() | .Other():\n        return \"failed\"\n    return f\"read {{n}}\"\n\ndef main(fs: Fs, stdout: Stdout):\n    stdout.print(said(() => chunked(fs, path=\"{folder}/folder\")?), said(() => chunked(fs, path=\"{folder}/good.txt\")?))\n    stdout.print(said(() => lined(fs, path=\"{folder}/bad.txt\")?), said(() => lined(fs, path=\"{folder}/good.txt\")?))\n"
    );
    let printed = printed_by("iter_fail", &source)?;
    std::fs::remove_dir_all(&place)?;
    assert_eq!(printed, "failed read 8\nfailed read 8\n");
    Ok(())
}

/// A field grown by a call that fails keeps what it had: the call runs before the field is read,
/// so a failure out of it leaves the field as the last `+=` that finished left it, and what the
/// calls print comes out in order.
#[test]
fn a_field_grown_by_a_call_that_fails_keeps_what_it_had() -> std::io::Result<()> {
    if !ready() {
        return Ok(());
    }
    prints_in_both_builds(
        "field_grown_by_failing_call",
        r#"error Bad:
    why: str

struct Writer:
    text = "start"
    total = 0

def risky(value: int, stdout: Stdout) -> str fails Bad:
    stdout.print("called", value)
    if value > 2: fail Bad(why="too big")
    return str(value)

def grow(ref out: Writer, value: int, stdout: Stdout) fails Bad:
    out.text += risky(value, stdout)?
    out.text += "," + risky(value + 1, stdout)?
    return

def main(stdout: Stdout):
    mut out = Writer()
    for value in [1, 2]:
        grow(ref out, value, stdout) except Bad(why):
            stdout.print("failed", why)
        stdout.print(out.text)
    got = risky(5, stdout) except Bad(why): f"<{why}>"
    out.text += got
    stdout.print(out.text)
    return
"#,
        "called 1\ncalled 2\nstart1,2\ncalled 2\ncalled 3\nfailed too big\nstart1,22\ncalled 5\nstart1,22<too big>\n",
    )
}

/// `text += "," + f()?` that fails leaves the text as it was, in a field, a `ref` parameter, and
/// `text = text + "," + f()?`: the pieces aren't added one at a time when a later one can fail,
/// since those before it would be in already.
#[test]
fn a_text_grown_by_pieces_one_of_which_fails_keeps_what_it_had() -> std::io::Result<()> {
    if !ready() {
        return Ok(());
    }
    prints_in_both_builds(
        "pieces_failing",
        r#"error Bad:
    why: str

struct Writer:
    text = "start"

def risky(value: int, stdout: Stdout) -> str fails Bad:
    stdout.print("called", value)
    if value > 2: fail Bad(why="too big")
    return str(value)

def grow(ref out: Writer, value: int, stdout: Stdout) fails Bad:
    out.text += "," + risky(value, stdout)? + "!"
    return

def grow_text(ref text: str, value: int, stdout: Stdout) fails Bad:
    text += "," + risky(value, stdout)?
    return

def rebuilt(ref text: str, value: int, stdout: Stdout) fails Bad:
    text = text + "," + risky(value, stdout)?
    return

def main(stdout: Stdout):
    mut out = Writer()
    mut text = "t"
    mut other = "o"
    for value in [2, 3]:
        grow(ref out, value, stdout) except Bad(why):
            stdout.print("failed", why)
        grow_text(ref text, value, stdout) except Bad(why):
            stdout.print("failed", why)
        rebuilt(ref other, value, stdout) except Bad(why):
            stdout.print("failed", why)
        stdout.print(out.text, text, other)
    return
"#,
        "called 2\ncalled 2\ncalled 2\nstart,2! t,2 o,2\n\
         called 3\nfailed too big\ncalled 3\nfailed too big\ncalled 3\nfailed too big\n\
         start,2! t,2 o,2\n",
    )
}

/// A failure in the first, a middle or the last piece of a `+=` leaves what's added to exactly as
/// it was: a text field, a `ref` text, `x = x + a? + b? + c?` and a list field, each failing at
/// each piece in turn, then with none failing, which adds every piece. Nothing is left held.
#[test]
fn a_failure_in_any_piece_of_a_sum_added_on_leaves_the_target_as_it_was() -> std::io::Result<()> {
    if !ready() {
        return Ok(());
    }
    let dir = folder("pieces_failing_anywhere")?;
    std::fs::write(dir.join("pieces_failing_anywhere.fen"), PIECES_FAILING_ANYWHERE)?;
    let failed = |at: u32| {
        let what = ["piece", "piece", "piece", "items"].map(|kind| format!("failed {kind} {at}\n")).concat();
        format!("{what}{at} t u v [0]\n")
    };
    let wanted = format!("{}{}{}0 t1-2-3 u1-2-3 v123 [0, 1, 2, 3]\n", failed(1), failed(2), failed(3));
    for how in [&[][..], &["--release"][..]] {
        let (printed, counts) = printed_and_counts(&dir, "pieces_failing_anywhere", how)?;
        assert_eq!(printed, wanted, "{how:?}");
        assert!(counts.ends_with(" live 0"), "{how:?}: {counts}");
    }
    std::fs::remove_dir_all(&dir)?;
    Ok(())
}

const PIECES_FAILING_ANYWHERE: &str = r#"error Bad:
    why: str

struct Box:
    text = "t"
    items = [0]

def piece(n: int, fails_at: int) -> str fails Bad:
    if n == fails_at: fail Bad(why=f"piece {n}")
    return str(n)

def items(n: int, fails_at: int) -> list[int] fails Bad:
    if n == fails_at: fail Bad(why=f"items {n}")
    return [n]

def grow_field(ref box: Box, fails_at: int) fails Bad:
    box.text += piece(1, fails_at=fails_at)? + "-" + piece(2, fails_at=fails_at)? + "-" + piece(3, fails_at=fails_at)?
    return

def grow_text(ref text: str, fails_at: int) fails Bad:
    text += piece(1, fails_at=fails_at)? + "-" + piece(2, fails_at=fails_at)? + "-" + piece(3, fails_at=fails_at)?
    return

def rebuild_text(ref text: str, fails_at: int) fails Bad:
    text = text + piece(1, fails_at=fails_at)? + piece(2, fails_at=fails_at)? + piece(3, fails_at=fails_at)?
    return

def grow_items(ref box: Box, fails_at: int) fails Bad:
    box.items += items(1, fails_at=fails_at)? + items(2, fails_at=fails_at)? + items(3, fails_at=fails_at)?
    return

def main(stdout: Stdout):
    for fails_at in [1, 2, 3, 0]:
        mut box = Box()
        mut text = "u"
        mut other = "v"
        grow_field(ref box, fails_at=fails_at) except Bad(why):
            stdout.print("failed", why)
        grow_text(ref text, fails_at=fails_at) except Bad(why):
            stdout.print("failed", why)
        rebuild_text(ref other, fails_at=fails_at) except Bad(why):
            stdout.print("failed", why)
        grow_items(ref box, fails_at=fails_at) except Bad(why):
            stdout.print("failed", why)
        stdout.print(fails_at, box.text, text, other, box.items)
    return
"#;

/// A failure in a function whose parameters take several lines, in a type's own `[]`, or in a
/// generator, whose rounds are run where it's looped over, names it.
#[test]
fn a_failure_names_the_function_however_it_is_written() -> std::io::Result<()> {
    if !ready() {
        return Ok(());
    }
    let program = |last: &str| {
        format!(
            "struct Pile:\n    items: list[int]\n\n    def [](self, at: int) -> int:\n        return self.items[at]\n\n\
             def at_last(\n    items: list[int],\n    past: int,\n) -> int:\n    return items[len(items) + past]\n\n\
             def steps(items: list[int]) -> Iterator[int]:\n    for at in range(9):\n        yield items[at]\n\n\
             def main(stdout: Stdout):\n    items = [1, 2]\n{last}"
        )
    };
    for (last, chain) in [
        (
            "    stdout.print(Pile(items)[5])\n",
            "= in `Pile.[]`\n= called from `main` at <dir>/named_in_chain.fen:19:18\n",
        ),
        (
            "    stdout.print(at_last(items, 0))\n",
            "= in `at_last`\n= called from `main` at <dir>/named_in_chain.fen:19:18\n",
        ),
        ("    for step in steps(items):\n        stdout.print(step)\n", "= in `steps`\n"),
    ] {
        let (_, said, code) = both_built_unpinned("named_in_chain", &program(last), &[])?;
        assert_eq!(code, Some(1));
        let found: String = said
            .lines()
            .map(str::trim)
            .filter(|line| line.starts_with("= "))
            .fold(String::new(), |all, line| all + line + "\n");
        assert_eq!(found, chain, "{said}");
    }
    Ok(())
}

/// A failure says its call chain under it: the function it failed in, then each call it left on
/// its way out, as it does in a dev build and with `--release`. An error raised with `fail` is said
/// where it was raised, each `?` it passed up through in the chain. A runaway recursion's chain
/// stays short: a call repeated in a row is said once, and two functions calling each other keep
/// only the ends of the chain, with nothing that depends on how deep the machine let it go.
#[test]
fn a_failure_says_its_call_chain() -> std::io::Result<()> {
    if !ready() {
        return Ok(());
    }
    let raised = "error Missing:\n    name: str\n\ndef find(name: str) -> int fails Missing:\n    \
                  if name == \"\": fail Missing(name=\"nobody\")\n    return len(name)\n\n\
                  def look(name: str) -> int fails Missing:\n    return find(name)? + 1\n\n\
                  def main(stdout: Stdout) fails Missing:\n    stdout.print(look(\"\")?)\n";
    let bouncing = "def ping(n: int) -> int:\n    return pong(n + 1)\n\ndef pong(n: int) -> int:\n    return ping(n + 1)\n\n\
                    def main(stdout: Stdout):\n    stdout.print(ping(0))\n";
    for how in [&[][..], &["--release"][..]] {
        let (_, said, code) = both_built_unpinned("raised_chain", raised, how)?;
        assert_eq!(code, Some(1));
        // A release names its files from where it was built, never the builder's folders.
        let at = if how.contains(&"--release") { "" } else { "<dir>/" };
        assert!(said.contains(&format!(" --> {at}raised_chain.fen:5:20\n")), "{how:?}: {said}");
        assert!(
            said.ends_with(&format!(
                "  = in `find`\n  = called from `look` at {at}raised_chain.fen:9:12\n  \
                 = called from `main` at {at}raised_chain.fen:12:18\n"
            )),
            "{how:?}: {said}"
        );
        let (_, said, _) = both_built_unpinned("bouncing_chain", bouncing, how)?;
        let calls = said.lines().filter(|line| line.contains("called from")).count();
        assert_eq!(calls, 2 * 16, "{how:?}: {said}");
        assert!(said.contains("  = ... more calls\n"), "{how:?}: {said}");
        assert!(
            said.ends_with(&format!("  = called from `main` at {at}bouncing_chain.fen:8:18\n")),
            "{how:?}: {said}"
        );
    }
    Ok(())
}

/// A failure opening a `with` over the standard library's source is said where the program calls
/// the source, in the function the `with` is in, with that function's chain under it, as a failure
/// inside any other call into the library is: a check the source's own code runs (`net.udp`), one in
/// a function of the library it calls (`net.listen`), and a failure it passes up (`fs.open`).
#[test]
fn a_failure_opening_a_with_says_the_call_and_its_chain() -> std::io::Result<()> {
    if !ready() {
        return Ok(());
    }
    // Each the same lines, so each says the same places.
    let opening = |(import, param, error): (&str, &str, &str), open: &str| {
        let arg = param.split(':').next().unwrap_or_default();
        format!(
            "{import}\n\ndef bound({param}) -> int fails {error}:\n    with {open}? as _:\n        return 1\n    \
             return 0\n\ndef main({param}, stdout: Stdout) fails {error}:\n    stdout.print(bound({arg})?)\n"
        )
    };
    let net = ("from std.net import Net, NetError", "net: Net", "NetError");
    let fs = ("from std.fs import Fs", "fs: Fs", "IoError");
    for (name, source) in [
        ("with_udp_chain", opening(net, "net.udp(port=99999)")),
        ("with_listen_chain", opening(net, "net.listen(port=99999)")),
        ("with_open_chain", opening(fs, "fs.open(\"missing.txt\")")),
    ] {
        for how in [&[][..], &["--release"][..]] {
            let (_, said, code) = both_built_unpinned(name, &source, how)?;
            assert_eq!(code, Some(1), "{name} {how:?}: {said}");
            let at = if how.contains(&"--release") { "" } else { "<dir>/" };
            assert!(said.contains(&format!(" --> {at}{name}.fen:4:10\n")), "{name} {how:?}: {said}");
            assert!(
                said.ends_with(&format!("  = in `bound`\n  = called from `main` at {at}{name}.fen:9:18\n")),
                "{name} {how:?}: {said}"
            );
        }
    }
    Ok(())
}

/// A failure leaving a `with` source the program writes passes up through the `with`'s call, as
/// it would out of the source's own function, so its chain names the function the `with` is in:
/// one a source raises, one it passes up from a call, one an arrow in it passes up, which says
/// the arrow's call and not the `with`'s twice, and one from a source inside another. A failure
/// in the `with`'s own block is the caller's, with no call of the source's in its chain.
#[test]
fn a_failure_leaving_a_with_source_of_the_programs_passes_up_through_its_call() -> std::io::Result<()> {
    if !ready() {
        return Ok(());
    }
    let program = |which: usize| {
        format!(
            "error Closed:\n    pass\n\ndef check(n: int) -> int fails Closed:\n    if n > 3:\n        \
             fail Closed()\n    return n\n\n\
             def apply(n: int, step: (int) -> int fails Closed) -> int fails Closed:\n    return step(n)?\n\n\
             def helped(n: int) -> with int fails Closed:\n    checked = check(n)?\n    lend checked\n\n\
             def arrowed(n: int) -> with int fails Closed:\n    stepped = apply(n, x => check(x)?)?\n    \
             lend stepped\n\n\
             def inner(n: int) -> with int fails Closed:\n    with helped(n)? as got:\n        lend got\n\n\
             def run(which: int, n: int) -> int fails Closed:\n    if which == 0:\n        \
             with helped(n)? as _:\n            return 1\n    if which == 1:\n        \
             with arrowed(n)? as _:\n            return 1\n    if which == 2:\n        \
             with helped(1)? as _:\n            fail Closed()\n    with inner(n)? as _:\n        \
             return 1\n    return 0\n\n\
             def main(stdout: Stdout) fails Closed:\n    stdout.print(run({which}, 5)?)\n"
        )
    };
    let chains: [&[(&str, &str)]; 4] = [
        &[("helped", "13:15"), ("run", "26:14"), ("main", "39:18")],
        &[
            ("arrowed", "17:29"),
            ("apply", "10:12"),
            ("arrowed", "17:15"),
            ("run", "29:14"),
            ("main", "39:18"),
        ],
        &[("main", "39:18")],
        &[("helped", "13:15"), ("inner", "21:10"), ("run", "34:10"), ("main", "39:18")],
    ];
    for (which, chain) in chains.into_iter().enumerate() {
        let name = format!("source_chain_{which}");
        for how in [&[][..], &["--release"][..]] {
            let (_, said, code) = both_built_unpinned(&name, &program(which), how)?;
            assert_eq!(code, Some(1), "{name} {how:?}: {said}");
            let at = if how.contains(&"--release") { "" } else { "<dir>/" };
            let (place, failed_in) = if which == 2 { ("33:13", "run") } else { ("6:9", "check") };
            assert!(said.contains(&format!("> {at}{name}.fen:{place}\n")), "{name} {how:?}: {said}");
            // The notes are indented by the gutter, which is wider for a two-digit line.
            let mut wanted = vec![format!("= in `{failed_in}`")];
            wanted.extend(
                chain
                    .iter()
                    .map(|(function, line)| format!("= called from `{function}` at {at}{name}.fen:{line}")),
            );
            let notes: Vec<&str> =
                said.lines().map(str::trim).skip_while(|line| !line.starts_with("= in ")).collect();
            assert_eq!(notes, wanted, "{name} {how:?}: {said}");
        }
    }
    Ok(())
}

/// A program, where it crashed, the function it crashed in, and the calls it says it left.
type SourceCrash<'a> = (String, &'a str, &'a str, &'a [(&'a str, &'a str)]);

/// A crash leaving a `with` source the program writes says the `with`'s call on its way out, as it
/// would leave a call of the source, so its chain names the function the `with` is in: one in the
/// source's own text, one in a function it calls, one in an arrow in it, which says the arrow's
/// call and not the `with`'s twice, one from a source inside another, and one in a standard
/// library source the source opens. Each skipped the function holding the `with`. So did an error
/// a standard library source inside it raises, which passes up the same way.
#[test]
fn a_crash_leaving_a_with_source_of_the_programs_says_its_call() -> std::io::Result<()> {
    if !ready() {
        return Ok(());
    }
    let program = |which: usize| {
        format!(
            "def nth(items: list[int], n: int) -> int:\n    return items[n]\n\n\
             def apply(n: int, step: (int) -> int) -> int:\n    return step(n)\n\n\
             def picked(items: list[int], n: int) -> with int:\n    got = items[n]\n    lend got\n\n\
             def via(items: list[int], n: int) -> with int:\n    got = nth(items, n)\n    lend got\n\n\
             def arrowed(items: list[int], n: int) -> with int:\n    got = apply(n, x => items[x])\n    \
             lend got\n\n\
             def inner(items: list[int], n: int) -> with int:\n    with picked(items, n) as got:\n        \
             lend got\n\n\
             def run(which: int, items: list[int]) -> int:\n    if which == 0:\n        \
             with picked(items, 9) as got:\n            return got\n    if which == 1:\n        \
             with via(items, 9) as got:\n            return got\n    if which == 2:\n        \
             with arrowed(items, 9) as got:\n            return got\n    with inner(items, 9) as got:\n        \
             return got\n\n\
             def main(stdout: Stdout):\n    stdout.print(run({which}, [1, 2, 3]))\n"
        )
    };
    let net = "from std.net import Net, NetError, UdpSocket\n\n\
               def socket(net: Net, port: int) -> with UdpSocket fails NetError:\n    \
               with net.udp(port=port)? as held:\n        lend held\n\n\
               def bound(net: Net) -> int fails NetError:\n    with socket(net, 99999)? as _:\n        \
               return 1\n    return 0\n\n\
               def main(net: Net, stdout: Stdout) fails NetError:\n    stdout.print(bound(net)?)\n";
    let opened = "from std.fs import Fs, File\n\ndef opened(fs: Fs, path: str) -> with File fails IoError:\n    \
                  with fs.open(path)? as file:\n        lend file\n\n\
                  def counted(fs: Fs) -> int fails IoError:\n    with opened(fs, \"missing.txt\")? as _:\n        \
                  return 1\n    return 0\n\n\
                  def main(fs: Fs, stdout: Stdout) fails IoError:\n    stdout.print(counted(fs)?)\n";
    let cases: [SourceCrash<'_>; 6] = [
        (program(0), "8:11", "picked", &[("run", "25:14"), ("main", "37:18")]),
        (program(1), "2:12", "nth", &[("via", "12:11"), ("run", "28:14"), ("main", "37:18")]),
        (
            program(2),
            "16:25",
            "arrowed",
            &[("apply", "5:12"), ("arrowed", "16:11"), ("run", "31:14"), ("main", "37:18")],
        ),
        (program(3), "8:11", "picked", &[("inner", "20:10"), ("run", "33:10"), ("main", "37:18")]),
        (net.to_owned(), "4:10", "socket", &[("bound", "8:10"), ("main", "13:18")]),
        (opened.to_owned(), "4:10", "opened", &[("counted", "8:10"), ("main", "13:18")]),
    ];
    for (which, (source, place, crashed_in, chain)) in cases.into_iter().enumerate() {
        let name = format!("source_crash_{which}");
        for how in [&[][..], &["--release"][..]] {
            let (_, said, code) = both_built_unpinned(&name, &source, how)?;
            assert_eq!(code, Some(1), "{name} {how:?}: {said}");
            let at = if how.contains(&"--release") { "" } else { "<dir>/" };
            assert!(said.contains(&format!("> {at}{name}.fen:{place}\n")), "{name} {how:?}: {said}");
            // The notes are indented by the gutter, which is wider for a two-digit line.
            let mut wanted = vec![format!("= in `{crashed_in}`")];
            wanted.extend(
                chain
                    .iter()
                    .map(|(function, line)| format!("= called from `{function}` at {at}{name}.fen:{line}")),
            );
            let notes: Vec<&str> =
                said.lines().map(str::trim).skip_while(|line| !line.starts_with("= in ")).collect();
            assert_eq!(notes, wanted, "{name} {how:?}: {said}");
        }
    }
    Ok(())
}

/// A crash in a range of a `parallel` call says the calls it left in the range, then the caller's:
/// the function it crashed in, the one that called that, the function the call is written in, and
/// `main`. A comprehension's and a `sum`'s, on one thread and on four, where most ranges run on
/// other threads than their caller's. Each said only `main`'s call, with nothing between.
#[test]
fn a_crash_in_a_parallel_range_says_the_calls_it_left_there() -> std::io::Result<()> {
    if !ready() || !crate::executables::threads_runtime_built() {
        return Ok(());
    }
    let source = "PRIMES = [2, 3, 5, 7, 11, 13, 17, 19, 23, 29]\n\n\
                  def prime(n: int) -> int:\n    return PRIMES[n]\n\n\
                  def part(kind: str, n: int) -> int:\n    if kind == \"squares\":\n        return n * n\n    \
                  return prime(n)\n\n\
                  def gathered(n: int) -> list[int]:\n    \
                  return [part(kind, n) for kind in parallel([\"squares\", \"prime\", \"squares\", \"prime\"])]\n\n\
                  def summed(n: int) -> int:\n    \
                  return sum(part(kind, n) for kind in parallel([\"squares\", \"prime\", \"squares\", \"prime\"]))\n\n\
                  def main(stdout: Stdout):\n    stdout.print(CALLED(50))\n";
    for (called, line) in [("gathered", "12:13"), ("summed", "15:16")] {
        let name = format!("crash_in_a_range_{called}");
        let dir = folder(&name)?;
        let program = dir.join(format!("{name}.fen"));
        std::fs::write(&program, source.replace("CALLED", called))?;
        let (program, executable) = (program.to_string_lossy().into_owned(), dir.join(&name));
        let output = executable.to_string_lossy().into_owned();
        let built = fennec(&["build", program.as_str(), "-o", &output], &dir)?;
        assert!(built.status.success(), "{}", String::from_utf8_lossy(&built.stderr));
        for threads in ["1", "4"] {
            let ran = Command::new(&executable).env("FENNEC_THREADS", threads).output_within()?;
            let (_, said, code) = apart_from(&dir, outcome(&ran));
            assert_eq!(code, Some(1), "{called}, {threads} threads: {said}");
            assert!(
                said.ends_with(&format!(
                    "  = in `prime`\n  = called from `part` at <dir>/{name}.fen:9:12\n  \
                     = called from `{called}` at <dir>/{name}.fen:{line}\n  \
                     = called from `main` at <dir>/{name}.fen:18:18\n"
                )),
                "{called}, {threads} threads: {said}"
            );
        }
        std::fs::remove_dir_all(&dir)?;
    }
    Ok(())
}

/// An error's call chain is kept as it leaves each call and made into text only when it's shown,
/// which changes nothing in what's said. A place left over and over by a recursion is said once;
/// two functions failing through each other keep both ends of the chain with the calls between
/// counted; and a `main` that gives back a value says its failure where it was raised, with the
/// chain under it and no note that isn't the program's, as a `main` that gives nothing back does.
/// A thousand failures caught, their chains never read, say nothing.
#[test]
fn a_failure_passed_up_says_its_chain_however_long() -> std::io::Result<()> {
    if !ready() {
        return Ok(());
    }
    let again = "error Deep:\n    left: int\n\ndef down(left: int) -> int fails Deep:\n    \
                 if left == 0: fail Deep(left=left)\n    return down(left - 1)? + 1\n\n\
                 def main(stdout: Stdout) fails Deep:\n    stdout.print(down(50)?)\n";
    let turns = |depth: u32| {
        format!(
            "error Deep:\n    left: int\n\ndef ping(left: int) -> int fails Deep:\n    \
             if left == 0: fail Deep(left=left)\n    return pong(left - 1)? + 1\n\n\
             def pong(left: int) -> int fails Deep:\n    if left == 0: fail Deep(left=left)\n    \
             return ping(left - 1)? + 1\n\ndef main(stdout: Stdout) fails Deep:\n    \
             stdout.print(ping({depth})?)\n"
        )
    };
    let given = "error Missing:\n    name: str\n\ndef find(name: str) -> int fails Missing:\n    \
                 if name == \"\": fail Missing(name=\"nobody\")\n    return len(name)\n\n\
                 def look(name: str) -> int fails Missing:\n    return find(name)? + 1\n\n\
                 def main(stdout: Stdout) -> int fails Missing:\n    got = look(\"\")?\n    \
                 stdout.print(got)\n    return 3\n";
    let caught = "error Bad:\n    code: int\n\ndef inner(code: int) -> int fails Bad:\n    \
                  if code % 3 == 0: fail Bad(code=code)\n    return code\n\n\
                  def middle(code: int) -> int fails Bad:\n    return inner(code)? + 1\n\n\
                  def outer(code: int) -> int fails Bad:\n    return middle(code)? + 1\n\n\
                  def main(stdout: Stdout):\n    mut total = 0\n    mut failed = 0\n    \
                  for code in range(3000):\n        got = outer(code) except Bad(): -1\n        \
                  if got < 0:\n            failed += 1\n        else:\n            total += got\n    \
                  stdout.print(total, failed)\n";
    for how in [&[][..], &["--release"][..]] {
        // A release names its files from where it was built, never the builder's folders.
        let at = if how.contains(&"--release") { "" } else { "<dir>/" };
        let (_, said, code) = both_built_unpinned("again_chain", again, how)?;
        assert_eq!(code, Some(1));
        assert!(
            said.ends_with(&format!(
                " --> {at}again_chain.fen:5:19\n  |\n5 |     if left == 0: fail Deep(left=left)\n  \
                 |                   ^^^^^^^^^^^^^^^^^^^^\n  |\n  = in `down`\n  \
                 = called from `down` at {at}again_chain.fen:6:12, more than once\n  \
                 = called from `main` at {at}again_chain.fen:9:18\n"
            )),
            "{how:?}: {said}"
        );
        // Each end keeps 16 places: the near one where it was raised, said above the chain, and
        // the 15 calls after it, then the far one's 16. Whichever function it's raised in, no
        // place from after the calls left out comes before them or is joined to one that does.
        for (depth, raised_in) in [(81, "pong"), (80, "ping")] {
            let (_, said, code) = both_built_unpinned("turns_chain", &turns(depth), how)?;
            assert_eq!(code, Some(1));
            let chain: Vec<&str> = said.lines().skip_while(|line| !line.starts_with("  = in `")).collect();
            let calls = chain.iter().filter(|line| line.contains("called from")).count();
            assert_eq!(calls, 15 + 16, "{how:?} {depth}: {said}");
            assert_eq!(
                chain.iter().position(|line| *line == "  = ... more calls"),
                Some(16),
                "{how:?} {depth}: {said}"
            );
            assert!(!said.contains("more than once"), "{how:?} {depth}: {said}");
            let other = if raised_in == "pong" { "ping" } else { "pong" };
            assert!(
                said.contains(&format!("  = in `{raised_in}`\n  = called from `{other}` at ")),
                "{how:?}: {said}"
            );
            assert!(
                said.ends_with(&format!("  = called from `main` at {at}turns_chain.fen:13:18\n")),
                "{how:?} {depth}: {said}"
            );
        }
        let (printed, said, code) = both_built_unpinned("given_chain", given, how)?;
        assert_eq!((printed.as_str(), code), ("", Some(1)), "{how:?}: {said}");
        assert_eq!(
            said,
            format!(
                "error: `main` failed: Missing(name=\"nobody\")\n --> {at}given_chain.fen:5:20\n  |\n\
                 5 |     if name == \"\": fail Missing(name=\"nobody\")\n  \
                 |                    ^^^^^^^^^^^^^^^^^^^^^^^^^^^\n  |\n  = in `find`\n  \
                 = called from `look` at {at}given_chain.fen:9:12\n  \
                 = called from `main` at {at}given_chain.fen:12:11\n"
            ),
            "{how:?}"
        );
        let (printed, said, code) = both_built_unpinned("caught_chain", caught, how)?;
        assert_eq!((printed.as_str(), said.as_str(), code), ("3004000 1000\n", "", Some(0)), "{how:?}");
    }
    Ok(())
}

#[test]
fn failures_match_what_was_pinned() -> std::io::Result<()> {
    if !ready() {
        return Ok(());
    }
    let print_after = "\n\ndef main(stdout: Stdout):\n    stdout.print(\"before\")\n";
    same_as_pinned(
        "overflow",
        &format!(
            "def f(n: int) -> int:\n    return n * 9223372036854775807{print_after}    stdout.print(f(3))\n"
        ),
    )?;
    same_as_pinned(
        "zero",
        &format!("def f(n: int) -> int:\n    return 10 // n{print_after}    stdout.print(f(0))\n"),
    )?;
    same_as_pinned(
        "outside",
        &format!("def f(n: int) -> int:\n    return [1, 2][n]{print_after}    stdout.print(f(2))\n"),
    )?;
    same_place_as_pinned(
        "before",
        &format!(
            "def f(n: int) -> int:\n    mut a = [1, 2]\n    a[n] = 3\n    return a[0]{print_after}    stdout.print(f(-3))\n"
        ),
    )?;
    // A format Fennec doesn't have is caught when the program's checked, before anything runs.
    let dir = folder("spec")?;
    let program = dir.join("spec.fen");
    std::fs::write(
        &program,
        format!("def f(n: int) -> int:\n    return n{print_after}    stdout.print(f\"{{f(1):z}}\")\n"),
    )?;
    let output = dir.join("spec").to_string_lossy().into_owned();
    let built = fennec(&["build", &program.to_string_lossy(), "-o", &output], &dir)?;
    assert!(!built.status.success());
    assert!(String::from_utf8_lossy(&built.stderr).contains("Fennec has no format `z`"));
    std::fs::remove_dir_all(&dir)?;
    same_as_pinned(
        "deep",
        &format!("def f(n: int) -> int:\n    return f(n + 1) + 1{print_after}    stdout.print(f(0))\n"),
    )
}

/// Text added above a function leaves the function's own text as it was, so it isn't compiled
/// again, whatever the function can fail with. Its text named each place in the source it might
/// say failed by how far into all the sources it was, and a closure by where it started, so one
/// line added at the top of a file moved those numbers in every function below it. Here the
/// functions index a list, pop a dict, sort by a closure and read JSON into a struct, whose
/// reader mixes places in this file with the standard library's. A comment added at the top
/// compiles none of them again, and a change to one function compiles it and its one caller
/// that holds a copy of it. The program prints the same each time.
#[test]
fn text_added_above_a_function_that_can_fail_doesnt_compile_it_again() -> std::io::Result<()> {
    if !ready() {
        return Ok(());
    }
    let dir = folder("edit_above")?;
    let program = dir.join("edit_above.fen");
    let (path, out) =
        (program.to_string_lossy().into_owned(), dir.join("edit_above").to_string_lossy().into_owned());
    let build = |text: String| -> std::io::Result<(usize, String)> {
        std::fs::write(&program, text)?;
        let built = fennec(&["build", &path, "-o", &out], &dir)?;
        assert!(built.status.success(), "{}", String::from_utf8_lossy(&built.stderr));
        // What it printed and, after it, what it said on standard error, where the cache says why
        // it couldn't read or keep something.
        let said =
            format!("{}{}", String::from_utf8_lossy(&built.stdout), String::from_utf8_lossy(&built.stderr));
        let ran = Command::new(&out).output_within()?;
        assert_eq!(
            String::from_utf8_lossy(&ran.stdout),
            "2 1 [3, 2, 1]
7
",
            "{said}"
        );
        let compiled = said.split("compiled ").nth(1).and_then(|rest| rest.split(' ').next());
        Ok((compiled.and_then(|count| count.parse().ok()).unwrap_or(usize::MAX), said))
    };
    let (compiled, said) = build(EDIT_ABOVE.to_owned())?;
    assert!(compiled > 5, "the first build compiles everything: {said}");
    let (compiled, said) = build(format!(
        "## nothing here

{EDIT_ABOVE}"
    ))?;
    assert_eq!(compiled, 0, "a comment added at the top: {said}");
    let changed = EDIT_ABOVE.replace(
        "    return items[at]
",
        "    return items[at] + 0
",
    );
    let (compiled, said) = build(changed)?;
    assert!(compiled <= 2, "one function changed: it, and the caller that holds a copy of it: {said}");
    let (compiled, said) = build(EDIT_ABOVE.to_owned())?;
    assert_eq!(compiled, 0, "as it first was: {said}");
    std::fs::remove_dir_all(&dir)
}

const EDIT_ABOVE: &str = r#"from std import json

struct Order:
    user: int
    item: str

def first(items: list[int], at: int) -> int:
    return items[at]

def popped(counts: dict[str, int], key: str) -> int:
    mut mine = counts
    return mine.pop(key) else 0

def by_size(items: list[int]) -> list[int]:
    return sorted(items, key=n => -n)

def read(text: str) -> int fails ParseError:
    order = json.loads[Order](text)?
    return order.user

def main(stdout: Stdout):
    stdout.print(first([1, 2, 3], 1), popped({"a": 1}, "a"), by_size([1, 3, 2]))
    got = read("{\"user\": 7, \"item\": \"x\"}") except ParseError(): -1
    stdout.print(got)
    return
"#;

/// A dict's key that holds blocks is hashed by what it holds, which the runtime reads into a tree
/// with a call for each level. Twenty thousand levels are hashed, on the main thread and in a
/// task. A million stop the program with exit code 1, saying the value is nested too deep, where
/// they ended it with a signal and no message.
#[test]
fn a_key_nested_too_deep_to_hash_stops_the_program_saying_so() -> std::io::Result<()> {
    if !ready() || !crate::executables::threads_runtime_built() {
        return Ok(());
    }
    let fixture =
        std::fs::read_to_string(Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/deep_key.fen"))?;
    let dir = folder("deep_key")?;
    for (depth, in_task) in [("20_000", false), ("20_000", true), ("1_000_000", false), ("1_000_000", true)] {
        let source = fixture
            .replace("DEPTH = 20_000", &format!("DEPTH = {depth}"))
            .replace("IN_TASK = False", if in_task { "IN_TASK = True" } else { "IN_TASK = False" });
        let (program, executable) = (dir.join("deep_key.fen"), dir.join("deep_key"));
        std::fs::write(&program, source)?;
        let built = fennec(
            &["build", "--release", &program.to_string_lossy(), "-o", &executable.to_string_lossy()],
            &dir,
        )?;
        assert!(built.status.success(), "{}", String::from_utf8_lossy(&built.stderr));
        let ran = Command::new(&executable).env("FENNEC_THREADS", "4").output_within()?;
        let printed = String::from_utf8_lossy(&ran.stdout);
        let said = without_asan_stack_warning(&String::from_utf8_lossy(&ran.stderr));
        let case = format!("{depth} deep, in a task: {in_task}");
        if depth == "20_000" {
            assert!(ran.status.success(), "{case}: {said}");
            assert_eq!(printed, "7\n", "{case}");
        } else {
            assert_eq!(ran.status.code(), Some(1), "{case}: {said}");
            assert_eq!(printed, "", "{case}");
            assert!(
                said.starts_with("error: a value is nested too deep to be a dict's key or a set's item"),
                "{case}: {said}"
            );
        }
    }
    std::fs::remove_dir_all(&dir)?;
    Ok(())
}

/// Compiled code may use half the program's stack, which leaves half for the runtime it calls. At
/// the deepest calls allowed, a key 2,000 levels deep is hashed, and one a million deep stops the
/// program saying so. A stack too small for both would end it with a signal and no message.
#[test]
fn the_deepest_calls_leave_the_runtime_its_half_of_the_stack() -> std::io::Result<()> {
    if !ready() {
        return Ok(());
    }
    let dir = folder("deepest_calls")?;
    let (program, executable) = (dir.join("deepest_calls.fen"), dir.join("deepest_calls"));
    let fixture = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/deepest_calls.fen");
    std::fs::copy(fixture, &program)?;
    let built = fennec(
        &["build", "--release", &program.to_string_lossy(), "-o", &executable.to_string_lossy()],
        &dir,
    )?;
    assert!(built.status.success(), "{}", String::from_utf8_lossy(&built.stderr));
    let run = |calls: u64, depth: u64| -> std::io::Result<(Option<i32>, String, String)> {
        let ran = Command::new(&executable)
            .env("CALLS", calls.to_string())
            .env("DEPTH", depth.to_string())
            .output_within()?;
        let said = without_asan_stack_warning(&String::from_utf8_lossy(&ran.stderr));
        Ok((ran.status.code(), String::from_utf8_lossy(&ran.stdout).into_owned(), said))
    };
    // The deepest calls allowed, to one in a thousand: how much stack each takes is LLVM's choice.
    let (mut allowed, mut refused) = (1_000, 1_000_000_000);
    while refused - allowed > allowed / 1_000 {
        let calls = if refused > allowed * 4 { allowed * 2 } else { u64::midpoint(allowed, refused) };
        let (code, printed, said) = run(calls, 0)?;
        if code == Some(0) {
            assert_eq!(printed, "right\n", "{calls} calls");
            allowed = calls;
        } else {
            assert_eq!(code, Some(1), "{calls} calls: {said}");
            assert!(said.starts_with("error: calls nested too deeply"), "{calls} calls: {said}");
            refused = calls;
        }
    }
    assert_eq!(run(allowed, 2_000)?, (Some(0), "right\n".to_owned(), String::new()), "{allowed} calls");
    let (code, printed, said) = run(allowed, 1_000_000)?;
    assert_eq!((code, printed.as_str()), (Some(1), ""), "{allowed} calls: {said}");
    assert!(
        said.starts_with("error: a value is nested too deep to be a dict's key or a set's item"),
        "{allowed} calls: {said}"
    );
    std::fs::remove_dir_all(&dir)
}

/// Reading a string key a dict doesn't have fails with the key in the message.
#[test]
fn a_missing_string_key_fails_as_pinned() -> std::io::Result<()> {
    if !ready() {
        return Ok(());
    }
    same_as_pinned(
        "missing_string_key",
        r#"def main(stdout: Stdout):
    counts: dict[str, int] = {"fox": 1}
    stdout.print(counts["a key long enough to live in a block"])
"#,
    )
}

/// A slice of bytes and a join of two can't fail, in a function that can't either: a slice holds
/// its bounds to the bytes, as a list's does, and a join only copies. Bounds below zero, past the
/// end and the wrong way round give what's there, down to nothing. The runtime's three calls for
/// bytes made from bytes are listed as unable to fail, so a helper that only slices or joins
/// needs no check after the call, and the count of unchecked calls doesn't trip on it.
#[test]
fn a_slice_and_a_join_of_bytes_give_whats_there_and_cant_fail() -> std::io::Result<()> {
    if !ready() {
        return Ok(());
    }
    prints_in_both_builds(
        "bytes_parts_and_joins",
        include_str!("../fixtures/bytes_parts_and_joins.fen"),
        BYTES_PARTS_AND_JOINS,
    )
}

const BYTES_PARTS_AND_JOINS: &str = r"bytes([116, 101, 115, 32]) bytes([116, 101, 120, 116]) bytes([])
bytes([]) bytes([98, 121, 116]) bytes([])
bytes([98, 121, 116]) bytes([98, 121]) bytes([]) bytes([98, 121, 116, 101, 115, 32, 111, 102, 32, 97, 32, 116, 101, 120, 116])
bytes([120, 116]) bytes([120, 116]) bytes([]) 15
bytes([]) bytes([98, 121, 120, 116]) 30
";

/// Programs whose `main` fails, each with what comes first in it, in every way it can: an error
/// of one type, one of several, one held in a block of its own, and only after printing.
const FAILING_MAINS: [(&str, &str); 4] = [
    (
        "declared",
        "def main(stdout: Stdout) fails Short:\n    stdout.print(short(1)?)\n    stdout.print(short(2)?)\n    stdout.print(\"not here\")\n",
    ),
    (
        "undeclared",
        "def main(stdout: Stdout):\n    stdout.print(short(1)?)\n    check(4)?\n    stdout.print(\"not here\")\n",
    ),
    (
        "several",
        "def main(stdout: Stdout):\n    stdout.print(short(1)?)\n    stdout.print(coded(2)?)\n    stdout.print(short(2)?)\n",
    ),
    (
        "held",
        "def main(stdout: Stdout):\n    stdout.print(coded(1)?)\n    stdout.print(held(2)?)\n    stdout.print(coded(3)?)\n",
    ),
];

const WHAT_MAINS_CALL: &str = r#"error Short:
    why: str

error Coded:
    code: int

error Held:
    items: list[int]
    table: dict[str, int]

def short(n: int) -> int fails Short:
    if n > 1: fail Short(why="too big")
    return n

def coded(n: int) -> int fails Coded:
    if n > 1: fail Coded(code=n)
    return n

def held(n: int) -> int fails Held:
    if n > 1: fail Held(items=[n, n], table={"k": n})
    return n

def check(n: int) fails Short:
    if n > 3: fail Short(why="the end")

"#;

/// A failing `main` says what was pinned, at the same place, after what it printed, and
/// the program ends with the same code.
#[test]
fn a_failing_main_ends_as_pinned() -> std::io::Result<()> {
    if !ready() {
        return Ok(());
    }
    let dir = folder("failing-main")?;
    let path = |file: &Path| file.display().to_string();
    for (name, main) in FAILING_MAINS {
        let program = dir.join(format!("{name}.fen"));
        std::fs::write(&program, format!("{WHAT_MAINS_CALL}{main}"))?;
        let executable = dir.join(name);
        let built = fennec(&["build", &path(&program), "-o", &path(&executable)], &dir)?;
        assert!(built.status.success(), "{name}: {}", String::from_utf8_lossy(&built.stderr));
        let ran = Command::new(&executable).output_within()?;
        let pinned_outcome = pinned_outcome(&format!("failing_main_{name}"))?;
        assert_eq!(apart_from(&dir, outcome(&ran)), pinned_outcome, "{name}");
        assert_eq!(ran.status.code(), Some(1), "{name}");
    }
    std::fs::remove_dir_all(&dir)?;
    Ok(())
}

#[test]
fn errors_of_several_types_go_up_and_show_as_pinned() -> std::io::Result<()> {
    if !ready() {
        return Ok(());
    }
    same_as_expected_in_both_builds(
        "errors_of_several_types",
        include_str!("../fixtures/errors_of_several_types.fen"),
    )
}

/// An error's notes natively: none to start with, each `add_note` changing only that error, not
/// a copy taken before, `==` and printing passing them over, a union of errors noting the error
/// it holds, and a failure reaching `main` or `expect` showing them under it. All as pinned, for
/// an error with cases as for one without.
#[test]
fn notes_go_with_errors_as_pinned() -> std::io::Result<()> {
    if !ready() {
        return Ok(());
    }
    let dir = folder("error-notes")?;
    let path = |file: &Path| file.display().to_string();
    let expected = "error Missing:\n    path: str\n\ndef load(path: str) -> int fails Missing:\n    mut m = Missing(path=path)\n    m.add_note(\"looked everywhere\")\n    fail m\n\ndef main(stdout: Stdout):\n    stdout.print(load(\"x\").expect(\"x is there\"))\n";
    for (name, source, note) in [
        (
            "notes",
            include_str!("../fixtures/error_notes.fen"),
            "note: while loading a long one\nnote: second line\n  and a third\n",
        ),
        ("expected", expected, "but it failed: Missing(path=\"x\")\nnote: looked everywhere\n"),
        (
            "cases",
            include_str!("../fixtures/error_notes_with_cases.fen"),
            "note: while dialing -3\nnote: second line\n  and a third\n",
        ),
    ] {
        let program = dir.join(format!("{name}.fen"));
        std::fs::write(&program, source)?;
        let executable = dir.join(name);
        let built = fennec(&["build", &path(&program), "-o", &path(&executable)], &dir)?;
        assert!(built.status.success(), "{name}: {}", String::from_utf8_lossy(&built.stderr));
        let ran = Command::new(&executable).output_within()?;
        let pinned_outcome = pinned_outcome(&format!("error_notes_{name}"))?;
        assert_eq!(apart_from(&dir, outcome(&ran)), pinned_outcome, "{name}");
        let said = String::from_utf8_lossy(&ran.stderr);
        assert!(said.contains(note), "{name}: {said}");
    }
    std::fs::remove_dir_all(&dir)?;
    Ok(())
}

/// A function that says `fails A | B`, with errors that have cases among them.
#[test]
fn failing_several_ways_matches_what_was_pinned() -> std::io::Result<()> {
    if !ready() {
        return Ok(());
    }
    same_as_expected_in_both_builds("fails_several_ways", include_str!("../fixtures/fails_several_ways.fen"))
}

/// A failed `assert` says all that was pinned, each side as it's shown.
#[test]
fn a_failed_assert_shows_each_side() -> std::io::Result<()> {
    if !ready() {
        return Ok(());
    }
    let setup = "struct Point:
    x: int
    label: str

struct Plain:
    x: int
    y: float

struct Shown:
    x: int

    def str(self, ref out: StrWriter):
        out.write(\"its own text\")

enum Light:
    Red
    Green

def seen(present: bool) -> int?:
    if present:
        return 3
    return None

def named(present: bool) -> str?:
    if present:
        return \"hi\"
    return None
";
    let conditions = [
        "1 + 1 == 3",
        "2 > 3",
        "2.5 <= 1.5",
        "True != True",
        "\"a\\nb\" == \"c\\\"d\"",
        "len([1]) >= 2",
        "\"q\" in [\"a\"]",
        "Plain(x=1, y=2.0) == Plain(x=2, y=2.0)",
        "Point(x=1, label=\"p\") == Point(x=2, label=\"q\")",
        "Shown(x=1) != Shown(x=1)",
        "Light.Red == .Green",
        "seen(True) is None",
        "seen(False) is not None",
        "named(True) is None",
        "named(False) is not None",
        "seen(True) == seen(False)",
        "[1, 2] == [1, 3]",
        "[\"a\"] == [\"b\"]",
        "{\"a\": 1} == {\"a\": 2}",
        "3 in [1, 2]",
        "1 not in [1, 2]",
        "\"z\" in {\"a\": 1}",
        "\"z\" in \"abc\"",
        "False",
        "1 == 1 and 1 == 2",
        "not True",
        "not (2 in [1, 2])",
        "not (seen(True) == 3)",
    ]
    .into_iter()
    .enumerate()
    .collect::<Vec<_>>();
    // Each builds on its own, so they build at once: one at a time took over a minute.
    let outcomes = crate::executables::at_once(&conditions, |_, (number, condition)| {
        let source =
            format!("{setup}\ndef main(stdout: Stdout):\n    stdout.print(1)\n    assert {condition}\n");
        both(&format!("assert_{number}"), &source)
    })?;
    for ((_, condition), ((ours_out, ours_err, ours_code), (jit_out, jit_err, jit_code))) in
        conditions.iter().zip(outcomes)
    {
        assert_eq!((&ours_out, ours_code), (&jit_out, jit_code), "{condition}");
        assert_eq!(ours_err, jit_err, "{condition}");
    }
    Ok(())
}

/// A failed `assert value fails Pattern` says what really happened, natively: what the call failed
/// with instead, or what it gave, and stops the program as a failed `assert` does.
#[test]
fn a_failed_assert_that_something_fails_says_what_happened() -> std::io::Result<()> {
    if !ready() {
        return Ok(());
    }
    let setup = "error Oops:\n    line: int\n\nstruct Config:\n    size: int\n\ndef load(text: str) -> Config fails Oops:\n    if text == \"bad\":\n        fail Oops(line=4)\n    return Config(size=len(text))\n";
    for (asserted, said) in [
        ("load(\"bad\") fails Oops(line=3)", "= help: it failed with Oops(line=4)"),
        ("load(\"good\") fails Oops()", "= help: it gave Config(size=4)"),
    ] {
        let source = format!(
            "{setup}\ndef main(stdout: Stdout):\n    assert load(\"bad\") fails Oops()\n    stdout.print(1)\n    assert {asserted}\n    stdout.print(2)\n"
        );
        let dir = folder("assert_fails_native")?;
        let program = dir.join("asserted.fen");
        std::fs::write(&program, &source)?;
        let executable = dir.join("asserted");
        let built =
            fennec(&["build", &program.to_string_lossy(), "-o", &executable.to_string_lossy()], &dir)?;
        assert!(built.status.success(), "{}", String::from_utf8_lossy(&built.stderr));
        let ran = Command::new(&executable).output_within()?;
        std::fs::remove_dir_all(&dir)?;
        let (out, err) = (String::from_utf8_lossy(&ran.stdout), String::from_utf8_lossy(&ran.stderr));
        assert_eq!(out, "1\n", "{asserted}: {err}");
        assert!(err.contains("this assertion failed") && err.contains(said), "{asserted}: {err}");
        assert_eq!(ran.status.code(), Some(1), "{asserted}");
    }
    Ok(())
}

/// A shift by a count that isn't one fails as pinned.
#[test]
fn a_bad_shift_fails_as_pinned() -> std::io::Result<()> {
    if !ready() {
        return Ok(());
    }
    same_as_pinned(
        "bad_shift",
        "def main(stdout: Stdout):
    for count in [1, 64]:
        stdout.print(1 << count)
",
    )
}

/// A float outside an int's range doesn't become one.
#[test]
fn a_float_too_big_for_an_int_fails_as_pinned() -> std::io::Result<()> {
    if !ready() {
        return Ok(());
    }
    same_as_pinned(
        "float_too_big",
        "def main(stdout: Stdout):
    huge = 1e300
    stdout.print(int(huge * huge / huge))
",
    )
}

/// An error and a struct holding a `str?`, each held as `X?` in another struct, compared, printed and
/// handed to a task and back: one layout, so a field and a local hold each the same way, where the
/// first layout held them in place and the finished one as blocks. The counts are as pinned: the
/// copies and blocks made converting between the two ways are gone.
#[test]
fn an_error_and_a_struct_holding_a_str_optional_are_held_one_way_everywhere() -> std::io::Result<()> {
    if !ready() {
        return Ok(());
    }
    prints_in_both_builds(
        "optional_texts_one_way",
        OPTIONAL_TEXTS_ONE_WAY,
        "Inner(label=\"a label long enough for a block 1\", note=None) True Lost(place=\"a place long enough for a block 2\", hint=None) True\nInner(label=\"a label long enough for a block 3\", note=None) None Lost(place=\"a place long enough for a block 2\", hint=None) True True 3\n",
    )?;
    assert_eq!(
        counts_of("optional_texts_one_way_counts", OPTIONAL_TEXTS_ONE_WAY)?,
        "copies 21 copied_bytes 1936 largest_copy 320 allocations 74 allocated_bytes 6784 live 0"
    );
    Ok(())
}

const OPTIONAL_TEXTS_ONE_WAY: &str = r#"error Lost:
    place: str
    hint: str?

struct Inner:
    label: str
    note: str?

struct Holder:
    maybe: Inner?
    why: Lost?
    count: int

def made(n: int) -> Holder:
    inner = Inner(label=f"a label long enough for a block {n}", note=f"a note long enough for a block {n}" if n % 2 == 0 else None)
    lost = Lost(place=f"a place long enough for a block {n}", hint=None if n % 2 == 0 else f"a hint long enough for a block {n}")
    return Holder(maybe=inner, why=lost, count=n)

def put(out: shared list[Holder], holder: Holder):
    lock out as ref held:
        held.append(holder)
    return

def main(stdout: Stdout):
    noise = [made(n + 10) for n in range(3)]
    holders = [made(n) for n in range(4)]
    first = holders[1].maybe else return
    stdout.print(first, first == made(1).maybe, holders[2].why, holders[2].why == made(2).why)
    shared out = list[Holder]()
    for at in [3, 2]:
        given = holders[at]
        with launch(() => put(out, given))?:
            pass
    lock out as held:
        kept = held[0].maybe else return
        stdout.print(kept, kept.note, held[1].why, held[0] == holders[3], held[1] == holders[2], len(noise))
    return
"#;

/// `?` in `main`, which then can fail: going on when nothing failed.
#[test]
fn a_main_giving_back_a_result_matches_what_was_pinned() -> std::io::Result<()> {
    if !ready() {
        return Ok(());
    }
    same_as_pinned(
        "main_gives_back",
        r#"def number(text: str) -> int fails InvalidValue:
    return int.parse(text)?

def main(stdout: Stdout):
    stdout.print(number("12")?)
    stdout.print("still here")
"#,
    )
}

/// A function that can fail in more than one way, however its error is then read.
#[test]
fn sets_of_errors_match_what_was_pinned() -> std::io::Result<()> {
    if !ready() {
        return Ok(());
    }
    same_as_pinned(
        "error_sets",
        r#"error NotFound:
    name: str

error TooWeak:
    level: int

error Plain:
    code: int

def weak(level: int) -> int fails TooWeak:
    if level < 5: fail TooWeak(level)
    return level

def named(name: str) -> str fails NotFound:
    if name == "": fail NotFound(name)
    return name

def challenge(name: str, level: int) -> str fails NotFound | TooWeak:
    who = named(name)?
    power = weak(level)?
    return f"{who} at {power}"

def three(name: str, level: int, code: int) -> str fails NotFound | Plain | TooWeak:
    if code > 0: fail Plain(code)
    return challenge(name, level)?

## Whether `challenge` fails with `error`, compared with the failure on the left.
def fails_with(name: str, level: int, error: NotFound | TooWeak) -> bool:
    _ = challenge(name, level) except why:
        return why == error
    return False

## The same, compared with the failure on the right.
def fails_by(name: str, level: int, error: NotFound | TooWeak) -> bool:
    _ = challenge(name, level) except why:
        return error == why
    return False

def main(stdout: Stdout):
    for name, level in [("ash", 7), ("kit", 1), ("", 9)]:
        text = challenge(name, level) except why:
            case TooWeak(level):
                stdout.print("weak", level)
                continue
            case _:
                error = why
                stdout.print("other", error, f"{error}")
                continue
        stdout.print(text)
    for code in [0, 3]:
        text = three("", level=1, code=code) except why:
            case Plain(code):
                stdout.print("plain", code)
                continue
            case NotFound(name):
                stdout.print("not found", len(name))
                continue
            case _:
                error = why
                stdout.print("other", error)
                continue
        stdout.print(text)
    kit = three("kit", level=1, code=0) except error:
        f"{error}"
    stdout.print(kit)
    stdout.print(fails_with("kit", 1, error=TooWeak(level=1)))
    stdout.print(fails_with("kit", 1, error=TooWeak(level=2)))
    stdout.print(fails_by("kit", 1, error=TooWeak(level=1)))
    stdout.print(not fails_with("kit", 1, error=TooWeak(level=1)))
    stdout.print(fails_with("ash", 7, error=TooWeak(level=1)))
    stdout.print(fails_with("", 1, error=NotFound(name="")))
    found = challenge("kit", 9) except NotFound() | TooWeak(): "failed"
    missing = challenge("", 9) except NotFound() | TooWeak(): "failed"
    stdout.print(found, missing)
"#,
    )
}

/// An error from a set that nothing handles ends the program as one error does: said at the `fail`
/// it started from, with the calls it passed up through.
#[test]
fn an_unhandled_error_of_a_set_fails_as_pinned() -> std::io::Result<()> {
    if !ready() {
        return Ok(());
    }
    same_as_pinned(
        "error_set_unhandled",
        "error NotFound:
    name: str

error TooWeak:
    level: int

def pick(level: int) -> int fails NotFound | TooWeak:
    if level < 0: fail NotFound(\"x\")
    if level < 5: fail TooWeak(level)
    return level

def main(stdout: Stdout) -> int:
    stdout.print(pick(9)?)
    stdout.print(pick(1)?)
    return 0
",
    )
}

/// `?` in `main` on an error fails the program, saying so at `main`.
#[test]
fn a_main_giving_back_an_error_fails_as_pinned() -> std::io::Result<()> {
    if !ready() {
        return Ok(());
    }
    same_as_pinned(
        "main_gives_back_an_error",
        r#"def number(text: str) -> int fails InvalidValue:
    return int.parse(text)?

def main(stdout: Stdout):
    stdout.print("first")
    stdout.print(number("twelve")?)
    stdout.print("never")
"#,
    )
}

/// A failure in a function with nothing else in it that can fail still says what went wrong.
#[test]
fn failing_calls_alone_in_a_function_fail_as_pinned() -> std::io::Result<()> {
    if !ready() {
        return Ok(());
    }
    for (name, call) in [
        ("alone_int", "int(1e300 * 1e300)"),
        ("alone_floor", "floor(1e300 * 1e300)"),
        ("alone_ceil", "ceil(1e300 * 1e300)"),
        ("alone_round", "round(1e300 * 1e300)"),
        ("alone_range", "range(0, 1, 0)"),
        ("alone_max", "max(empty)"),
        ("alone_min", "min(empty)"),
        ("alone_shift", "1 << 64"),
    ] {
        same_as_pinned(
            name,
            &format!(
                "from std.math import ceil, floor

def main(stdout: Stdout):
    empty: list[int] = []
    stdout.print(len(empty))
    stdout.print({call})
"
            ),
        )?;
    }
    Ok(())
}

/// A function whose only way to fail is one of these still says it can, so it builds.
#[test]
fn a_function_failing_only_in_max_min_or_a_key_builds() -> std::io::Result<()> {
    if !ready() {
        return Ok(());
    }
    same_as_expected_in_both_builds(
        "fails_only_in_max",
        r#"def top(values: list[int]) -> int:
    return max(values)

def smallest(values: list[int]) -> int:
    return min(values)

def longest(words: list[str]) -> str:
    return max(words, key=word => len(word))

def shortest(words: list[str]) -> str:
    return min(words, key=word => len(word))

def gone(ref ages: dict[str, int]):
    _ = ages["nine"]
    ages.discard("nine")

def main(stdout: Stdout):
    values = [1, 9, 2]
    mut ages = {"nine": 9}
    stdout.print(top(values), smallest(values))
    stdout.print(longest(["a", "bcd"]), shortest(["a", "bcd"]))
    gone(ref ages)
    stdout.print(ages)
    gone(ref ages)
    stdout.print("never")
"#,
    )
}

/// A failing property test shrinks a float, a struct and an input whose body passes a failure up
/// through LLVM, rather than running again another way.
#[test]
fn every_failing_property_test_shrinks_through_llvm() -> std::io::Result<()> {
    if !ready() {
        return Ok(());
    }
    let dir = folder("test_shrinking_all")?;
    let program = dir.join("shrinking.fen");
    std::fs::write(
        &program,
        "\
struct Point:
    x: int
    y: int

def parsed(text: str) -> int fails InvalidValue:
    return int.parse(text)?

test \"floats stay small\" for x: float:
    assert x < 3.5

test \"points stay near\" for p: Point:
    assert p.x < 50

test \"texts are numbers\" for text: str:
    n = parsed(text)?
    assert n >= 0
",
    )?;
    let path = program.to_string_lossy().into_owned();
    let ran = fennec(&["test", "--all", "--verbose", &path], &dir)?;
    let said = String::from_utf8_lossy(&ran.stderr);
    std::fs::remove_dir_all(&dir)?;
    assert!(!ran.status.success(), "{said}");
    assert!(!said.contains("LLVM can't build"), "{said}");
    assert!(said.contains("it failed for x = 4.0;"), "{said}");
    assert!(said.contains("it failed for p = Point(x=50, y=0)"), "{said}");
    assert!(said.contains("it failed for text = \"\""), "{said}");
    Ok(())
}

/// A property test takes each kind of value a program declares or writes, and says what it failed
/// for. All but the plain ones checked, and then stopped the test with "LLVM couldn't build it".
#[test]
fn a_property_test_takes_every_kind_of_input() -> std::io::Result<()> {
    if !ready() {
        return Ok(());
    }
    let dir = folder("test_inputs_of_every_kind")?;
    let program = dir.join("inputs.fen");
    std::fs::write(
        &program,
        r#"from std import json

enum Tree[T]:
    Fork(left: Tree[T], right: Tree[T], extra: Tree[T])
    Leaf(value: T)

enum Hue:
    Red
    Mix(part: int, name: str)

struct Box[T]:
    item: T
    names = dict[str, T]()

error Lost:
    at: int?

struct Ruled:
    size: int where size > 0

type Either = int | str

def leaves(tree: Tree[int]) -> int:
    match tree:
        case .Fork(left, right, extra): return leaves(left) + leaves(right) + leaves(extra)
        case .Leaf(_): return 1

test "a type that holds itself" for tree: Tree[int]: assert leaves(tree) % 2 == 1
test "a generic type" for box: Box[Hue]: assert json.loads[Box[Hue]](json.dumps(box))? == box
test "an error and an alias" for lost: Lost, either: Either: assert (lost, either) == (lost, either)
test "collections" for rows: list[dict[int, set[str]]], few: array[float, 3]:
    assert rows == rows and len(few) == 3
test "sized numbers" for byte: u8, low: i8, wide: u64, half: f32:
    assert byte <= 255 and low >= -128 and wide >= 0 and half < 500.0
test "bytes" for data: bytes: assert bytes(list(data)) == data

test "a failing one" for box: Box[Either]: assert str(box) == ""
test "one with a rule" for ruled: Ruled?: assert ruled is None
"#,
    )?;
    let path = program.to_string_lossy().into_owned();
    let ran = fennec(&["test", "--all", &path], &dir)?;
    let (told, said) = (String::from_utf8_lossy(&ran.stdout), String::from_utf8_lossy(&ran.stderr));
    std::fs::remove_dir_all(&dir)?;
    assert!(told.ends_with("6 passed, 2 failed\n"), "{told}{said}");
    assert!(said.contains("it failed for box = Box(item=0, names={})"), "{said}");
    assert!(said.contains("error: `fennec test` can't make values of `Ruled` yet"), "{said}");
    Ok(())
}

/// A failure a test's body passes up with `?` fails the test through LLVM, and running it again
/// says what the failure was.
#[test]
fn a_failure_passed_up_fails_a_test_through_llvm() -> std::io::Result<()> {
    if !ready() {
        return Ok(());
    }
    let dir = folder("test_passed_up")?;
    let program = dir.join("up.fen");
    for (name, body) in [
        ("passed_up", "(fs: Fs):\n    _ = fs.read_text(\"gone\")?\n"),
        ("fails", ":\n    fail Oops(\"broken\")\n"),
        ("fails_inside", ":\n    for _ in range(1):\n        if True:\n            fail Oops(\"broken\")\n"),
        // The function it makes of this gives back a result it can't see from the statements.
        (
            "fails_in_a_match",
            ":\n    match 1:\n        case 1:\n            fail Oops(\"broken\")\n        case _:\n            pass\n",
        ),
    ] {
        let source = format!("error Oops:\n    reason: str\n\ntest \"{name}\"{body}");
        std::fs::write(&program, source)?;
        let path = program.to_string_lossy().into_owned();
        let ran = fennec(&["test", "--all", &path], &dir)?;
        let said = String::from_utf8_lossy(&ran.stderr);
        assert!(!ran.status.success(), "{name}: {said}");
        assert!(said.contains("the test failed with"), "{name}: {said}");
        assert!(!said.contains("through LLVM"), "{name}: {said}");
    }
    std::fs::remove_dir_all(&dir)?;
    Ok(())
}

/// What a program said on standard error, without `AddressSanitizer`'s own warning that it was told
/// of a jump off a stack it takes for too big to be one, which it gives as a program stops from a
/// deep stack. Only that warning's three lines go: anything else it says is kept.
fn without_asan_stack_warning(said: &str) -> String {
    let mut kept = String::with_capacity(said.len());
    let mut lines = said.lines().peekable();
    while let Some(line) = lines.next() {
        if line.starts_with("==")
            && line.contains("WARNING: ASan is ignoring requested __asan_handle_no_return")
        {
            lines.next_if(|next| *next == "False positive error reports may follow");
            lines.next_if(|next| {
                next.starts_with("For details see https://github.com/google/sanitizers/issues/189")
            });
            continue;
        }
        kept.push_str(line);
        kept.push('\n');
    }
    kept
}

/// `expect`'s reason can be any text, as an f-string's is, worked out before it's known whether the
/// call failed. Each checked, and stopped the build: "it calls `expect` without a reason written
/// out".
#[test]
fn expects_reason_can_be_worked_out() -> std::io::Result<()> {
    if !ready() {
        return Ok(());
    }
    let source = r#"def parse(text: str) -> int fails InvalidValue:
    return int.parse(text)?

def main(stdout: Stdout):
    for text in ["12", "a text long enough for a block of its own"]:
        reason = f"it is {len(text)} characters"
        stdout.print(parse(text).expect(reason), parse("7").expect(f"{reason}, all digits"))
"#;
    let dir = folder("expect_worked_out")?;
    let program = dir.join("expect_worked_out.fen");
    std::fs::write(&program, source)?;
    let ran = fennec(&["run", &program.to_string_lossy()], &dir)?;
    let err = String::from_utf8_lossy(&ran.stderr);
    assert_eq!(String::from_utf8_lossy(&ran.stdout), "12 7\n", "{err}");
    let wanted = "error: this was expected to succeed (it is 41 characters), but it failed: InvalidValue(";
    assert!(err.contains(wanted), "{err}");
    std::fs::remove_dir_all(&dir)
}

/// An error holding a value whose type has its own `def str` says it as that shows it, in its
/// message, in text, in a list, and where the program ends with it. Each showed the value's fields:
/// `Lost(held=Bad(n=2))`.
#[test]
fn an_error_shows_what_it_holds_by_its_own_str() -> std::io::Result<()> {
    if !ready() {
        return Ok(());
    }
    let source = r#"struct Bad:
    n: int

    def str(self, ref out: StrWriter):
        out.write(f"number {self.n}")

error Lost:
    held: Bad

def lose(n: int) -> int fails Lost:
    if n < 100:
        fail Lost(Bad(n))
    return n

def main(stdout: Stdout) fails Lost:
    got = lose(2) except why:
        stdout.print(why.message())
        stdout.print(f"{why}", why, [why])
        0
    stdout.print(got)
    stdout.print(lose(3)?)
"#;
    let dir = folder("own_str_in_error")?;
    let program = dir.join("own_str_in_error.fen");
    let run = |source: &str| {
        std::fs::write(&program, source)?;
        let ran = fennec(&["run", &program.to_string_lossy()], &dir)?;
        std::io::Result::Ok((
            String::from_utf8_lossy(&ran.stdout).into_owned(),
            String::from_utf8_lossy(&ran.stderr).into_owned(),
        ))
    };
    let (out, err) = run(source)?;
    let shown = "Lost(held=number 2)";
    assert_eq!(out, format!("{shown}\n{shown} {shown} [{shown}]\n0\n"), "{err}");
    assert!(err.contains("`main` failed: Lost(held=number 3)"), "{err}");
    // `expect` alone, so nothing else in the program shows the error.
    let expects = source.split("def main").next().unwrap_or_default().to_owned()
        + "def main(stdout: Stdout):\n    stdout.print(lose(4).expect(\"it's there\"))\n";
    let (_, err) = run(&expects)?;
    assert!(err.contains("but it failed: Lost(held=number 4)"), "{err}");
    std::fs::remove_dir_all(&dir)
}

/// An error's field can be a generic type's copy, as `Box[str]` is. Making one stopped the build:
/// "the IR isn't sound: field value `_0` has the wrong type".
#[test]
fn an_error_holds_a_generic_types_copy() -> std::io::Result<()> {
    if !ready() {
        return Ok(());
    }
    let source = r#"struct Box[T]:
    one: T

error Refused:
    word: Box[str]
    counts: list[Box[int]]

def enter(word: Box[str]) -> int fails Refused:
    if len(word.one) > 5: fail Refused(word, [Box(len(word.one))])
    return len(word.one)

def main(stdout: Stdout):
    for word in ["short", "a word long enough for a block of its own"]:
        size = enter(Box(word)) except why:
            stdout.print(why)
            len(why.word.one) + why.counts[0].one
        stdout.print(size)
"#;
    let wanted = "5\nRefused(word=Box(one=\"a word long enough for a block of its own\"), \
                  counts=[Box(one=41)])\n82\n";
    prints_holding_nothing("generic_in_error", source, wanted)
}

const ERRORS_COMPARED: &str = r#"error Low:
    Bad(rows: list[list[int]], at: float)
    Plain

error Lost:
    n: int
    rows: list[list[int]]

struct Holder:
    why: Lost
    low: Low
    n: int

def lost(n: int, noted: bool) -> int fails Lost:
    mut why = Lost(n, [[n], [2]])
    if noted: why.add_note("a note long enough for a block of its own")
    fail why

def low(n: int, noted: bool) -> int fails Low:
    mut why = Low.Bad([[n]], 0.0 if n > 1 else -0.0)
    if noted: why.add_note("another")
    fail why

def caught(n: int, noted: bool) -> Lost:
    _ = lost(n, noted=noted) except why: return why
    return Lost(0, [])

def caught_low(n: int, noted: bool) -> Low:
    _ = low(n, noted=noted) except why: return why
    return .Plain

def held(n: int, noted: bool) -> Holder:
    return Holder(caught(n, noted=noted), caught_low(n, noted=noted), n)

def main(stdout: Stdout):
    a = caught(1, noted=False)
    b = caught(1, noted=True)
    c = caught(2, noted=True)
    stdout.print(a == b, b == a, a == c, [a] == [b], [b] == [b], (a, 1) == (b, 1), a in [c, b], [c, b].index(a))
    x = caught_low(1, noted=False)
    y = caught_low(1, noted=True)
    z = caught_low(2, noted=False)
    stdout.print(x == y, x == z, [x] == [y], x == .Plain, y in [z, x])
    p = held(1, noted=False)
    q = held(1, noted=True)
    r = held(2, noted=True)
    stdout.print(p == q, p == r, [p] == [q], {1: p} == {1: q}, {1: a} == {1: b}, {1: a} == {1: c})
    one: Lost? = a
    two: Lost? = b
    stdout.print(one == two)
    seen = {a, b, c}
    stdout.print(len(seen), a in seen, b in {a: 1}, {held(1, noted=False): 5}[held(1, noted=True)])
    stdout.print(len({[a], [b], [c]}), len({(a, 1), (b, 1)}), len({held(1, noted=False), held(1, noted=True)}))
"#;

/// Two errors are equal when their fields are, whatever they hold and whatever notes they carry,
/// on their own, in a list, a tuple, a struct or an optional, and as a key. One holding a list of
/// lists, or a dict of them, was never equal to another.
#[test]
fn errors_are_equal_when_their_fields_are() -> std::io::Result<()> {
    if !ready() {
        return Ok(());
    }
    let wanted = "True True False True True True True 1\n\
                  True False True False True\n\
                  True False True True True False\n\
                  True\n\
                  2 True True 5\n\
                  2 1 1\n";
    prints_holding_nothing("errors_compared", ERRORS_COMPARED, wanted)
}

const TASK_FAILS_EITHER_WAY: &str = r#"from std.concurrent import Closed, Crashed, Inbox

error Lost:
    n: int
    why: str

error Other:
    text: str

def lose(n: int) -> int fails Lost:
    if n == 2: fail Lost(n, "a reason long enough for a block of its own")
    return n

def work(n: int, stdout: Stdout) fails Other:
    if n == 1: fail Other("a text long enough for a block of its own")
    stdout.print("worked", n)

def read(inbox: Inbox[str], n: int, stdout: Stdout) fails Other:
    for text in inbox:
        stdout.print(text)
    work(n, stdout)?

def prints(n: int, stdout: Stdout) fails Crashed | Lost:
    with launch(() => stdout.print("gave", lose(n)?))?:
        pass

def works(n: int, stdout: Stdout) fails Crashed | Lost | Other:
    with launch(() => work(lose(n)?, stdout))?:
        pass

def reads(n: int, stdout: Stdout) fails Crashed | Lost | Other:
    with launch((inbox) => read(inbox, lose(n)?, stdout))? as sender:
        sender.send("a message long enough for a block of its own") except Closed(): return

def main(stdout: Stdout):
    for n in range(3):
        prints(n, stdout) except why: stdout.print("stopped", why)
        works(n, stdout) except why: stdout.print("stopped", why)
        reads(n, stdout) except why: stdout.print("stopped", why)
"#;

/// A task fails with what a `?` in what its call's given passes up, as with what the call fails
/// with. Where only the first can fail the build stopped, "internal error: once rewritten for
/// running", and where both can, the task's failure was read as the wrong error: the runtime
/// stopped, calling it a bug in Fennec.
#[test]
fn a_task_fails_with_what_its_call_is_given_too() -> std::io::Result<()> {
    if !ready() {
        return Ok(());
    }
    let message = "a message long enough for a block of its own";
    let other = "stopped Other(text=\"a text long enough for a block of its own\")\n";
    let lost = "stopped Lost(n=2, why=\"a reason long enough for a block of its own\")\n";
    let wanted =
        format!("gave 0\nworked 0\n{message}\nworked 0\ngave 1\n{other}{message}\n{other}{}", lost.repeat(3));
    prints_holding_nothing("task_fails_either_way", TASK_FAILS_EITHER_WAY, &wanted)
}

/// `case NetError.Busy:` takes the network's `Busy`, where the disk's error has a `Busy` too. The
/// name of the type was dropped before the build, so the first error with a `Busy` was asked about,
/// and the network's went to `case _:`: a silent wrong answer. One that names what its case holds
/// didn't build.
#[test]
fn errors_whose_cases_share_names_are_told_apart() -> std::io::Result<()> {
    if !ready() {
        return Ok(());
    }
    prints_holding_nothing(
        "errors_whose_cases_share_names",
        include_str!("../fixtures/errors_whose_cases_share_names.fen"),
        include_str!("../fixtures/errors_whose_cases_share_names.out"),
    )
}
