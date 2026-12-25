//! `with` blocks and sources: a cleanup runs, innermost first, however the block is left.

use std::path::Path;
use std::process::Command;

use crate::executables::{FENNEC_DEADLINE, Within, runtime_built};

use super::common::{
    count, counts_of, fennec, folder, printed_by, prints_holding_nothing, prints_in_both_builds, ready,
    same_as_expected_in_both_builds,
};

/// Three `with` blocks inside each other, over a source whose cleanup says it ran, left from the
/// innermost every way it can be: falling out, `return`, `break`, a `?`, a `fail`, a `fail` in a
/// loop of its own, `continue`, and a launched task's failure. Each cleanup runs once, innermost
/// first, on every way out, as it did before a block's cleanup was written once and failures
/// left it to that.
const EVERY_WAY_OUT: &str = r#"from std.concurrent import Closed, Crashed

error Shut:
    name: str

def guarded(name: str, stdout: Stdout) -> with str fails Shut:
    stdout.print("open", name)
    lend name except:
        stdout.print("failed out of", name)
    stdout.print("closed", name)

def checked(n: int) -> int fails Shut:
    if n == 3:
        fail Shut(name="checked")
    return n

def task_fails() fails Shut:
    fail Shut(name="task")

def through(way: int, stdout: Stdout) -> int fails Shut | Closed | Crashed:
    for round in range(2):
        with guarded("a", stdout)? as a:
            with guarded("b", stdout)? as b:
                with guarded("c", stdout)? as c:
                    if way == 1:
                        return 1
                    if way == 2:
                        break
                    if way == 3:
                        got = checked(3)?
                        stdout.print("not here", got)
                    if way == 4:
                        fail Shut(name="block")
                    if way == 5:
                        for k in range(3):
                            if k == 1:
                                fail Shut(name="loop")
                    if way == 6 and round == 0:
                        continue
                    if way == 7:
                        with launch(() => task_fails())?:
                            stdout.print("in", a, b, c)
                    stdout.print("end of block", round)
        stdout.print("round", round)
    return 0

def main(stdout: Stdout):
    for way in range(8):
        stdout.print("way", way)
        got = through(way, stdout) except why:
            stdout.print("failed", why)
            -1
        stdout.print("gave", got)
    return
"#;

#[test]
fn every_way_out_of_nested_with_blocks_cleans_up_innermost_first() -> std::io::Result<()> {
    if !ready() || !crate::executables::threads_runtime_built() {
        return Ok(());
    }
    prints_in_both_builds(
        "every_way_out",
        EVERY_WAY_OUT,
        "way 0\nopen a\nopen b\nopen c\nend of block 0\nclosed c\nclosed b\nclosed a\nround 0\nopen a\nopen b\nopen c\nend of block 1\nclosed c\nclosed b\nclosed a\nround 1\ngave 0\nway 1\nopen a\nopen b\nopen c\nclosed c\nclosed b\nclosed a\ngave 1\nway 2\nopen a\nopen b\nopen c\nclosed c\nclosed b\nclosed a\ngave 0\nway 3\nopen a\nopen b\nopen c\nfailed out of c\nfailed out of b\nfailed out of a\nfailed Shut(name=\"checked\")\ngave -1\nway 4\nopen a\nopen b\nopen c\nfailed out of c\nfailed out of b\nfailed out of a\nfailed Shut(name=\"block\")\ngave -1\nway 5\nopen a\nopen b\nopen c\nfailed out of c\nfailed out of b\nfailed out of a\nfailed Shut(name=\"loop\")\ngave -1\nway 6\nopen a\nopen b\nopen c\nclosed c\nclosed b\nclosed a\nopen a\nopen b\nopen c\nend of block 1\nclosed c\nclosed b\nclosed a\nround 1\ngave 0\nway 7\nopen a\nopen b\nopen c\nin a b c\nfailed out of c\nfailed out of b\nfailed out of a\nfailed Shut(name=\"task\")\ngave -1\n",
    )
}

/// Leaving a `with` block from a `case` arm under `except why:`, or from the one case of
/// `except Case():`, runs its source's cleanup as leaving from anywhere else in the block does:
/// `return`, `break` and `continue` from a named case, from `case _:` and from the one case, from
/// nested blocks, and a `fail`, which runs the `lend`'s `except:` first.
#[test]
fn leaving_from_an_except_arm_runs_the_with_cleanup() -> std::io::Result<()> {
    if !ready() {
        return Ok(());
    }
    prints_in_both_builds(
        "except_arms_leave",
        EXCEPT_ARMS_LEAVE,
        "open named 0 0\nkept 0\nclose named 0 0\nopen named 0 1\ncaught 1\nclose named 0 1\nopen other 0 0\nkept 0\nclose other 0 0\nopen other 0 1\nother Refused.Big(code=1)\nclose other 0 1\nopen one 0 0\nkept 0\nclose one 0 0\nopen one 0 1\nclose one 0 1\ngave 1 9 7\nopen named 1 0\nkept 0\nclose named 1 0\nopen named 1 1\ncaught 1\nclose named 1 1\nopen other 1 0\nkept 0\nclose other 1 0\nopen other 1 1\nother Refused.Big(code=1)\nclose other 1 1\nopen one 1 0\nkept 0\nclose one 1 0\nopen one 1 1\nclose one 1 1\ngave -1 -1 -1\nopen named 2 0\nkept 0\nclose named 2 0\nopen named 2 1\ncaught 1\nclose named 2 1\nopen other 2 0\nkept 0\nclose other 2 0\nopen other 2 1\nother Refused.Big(code=1)\nclose other 2 1\nopen one 2 0\nkept 0\nclose one 2 0\nopen one 2 1\nclose one 2 1\ngave -1 -1 -1\nopen outer\nopen inner\nclose inner\nclose outer\ngave 1\nopen failed\nundo failed\nfailed with 11\n",
    )
}

const EXCEPT_ARMS_LEAVE: &str = r#"error Refused:
    Big(code: int)
    Odd(code: int)

error Small:
    code: int

def capped(n: int, limit: int) -> int fails Refused:
    if n > limit: fail .Big(code=n)
    return n

def tiny(n: int) -> int fails Small:
    if n > 0: fail Small(code=n)
    return n

def ward(name: str, stdout: Stdout) -> with str:
    stdout.print("open", name)
    lend name except:
        stdout.print("undo", name)
    stdout.print("close", name)

def named(stdout: Stdout, leave: int) -> int:
    for i in range(2):
        with ward(f"named {leave} {i}", stdout) as _:
            got = capped(i, limit=0) except why:
                case.Big(code):
                    stdout.print("caught", code)
                    if leave == 0: return code
                    if leave == 1: break
                    continue
                case.Odd(code):
                    code
            stdout.print("kept", got)
    return -1

def other(stdout: Stdout, leave: int) -> int:
    for i in range(2):
        with ward(f"other {leave} {i}", stdout) as _:
            got = capped(i, limit=0) except why:
                case.Odd(code):
                    code
                case _:
                    stdout.print("other", f"{why}")
                    if leave == 0: return 9
                    if leave == 1: break
                    continue
            stdout.print("kept", got)
    return -1

def one(stdout: Stdout, leave: int) -> int:
    for i in range(2):
        with ward(f"one {leave} {i}", stdout) as _:
            if leave == 0:
                got = tiny(i) except Small(): return 7
                stdout.print("kept", got)
            elif leave == 1:
                got = tiny(i) except Small(): break
                stdout.print("kept", got)
            else:
                got = tiny(i) except Small(): continue
                stdout.print("kept", got)
    return -1

def nested(stdout: Stdout) -> int:
    with ward("outer", stdout) as _:
        with ward("inner", stdout) as _:
            got = capped(1, limit=0) except why:
                case.Big(code):
                    return code
                case.Odd(code):
                    code
            stdout.print("kept", got)
    return -1

def failed(stdout: Stdout) -> int fails Refused:
    with ward("failed", stdout) as _:
        got = capped(1, limit=0) except why:
            case.Big(code):
                fail .Odd(code=code + 10)
            case.Odd(code):
                code
        stdout.print("kept", got)
    return -1

def main(stdout: Stdout):
    for leave in range(3):
        stdout.print("gave", named(stdout, leave), other(stdout, leave), one(stdout, leave))
    stdout.print("gave", nested(stdout))
    code = failed(stdout) except why:
        case.Odd(code):
            code
        case.Big(code):
            code
    stdout.print("failed with", code)
"#;

/// A function, constant or module a `with` source names is its own wherever it's written in, though
/// the caller has a name of its own the same: a loop's, a parameter's, a case's, a local's, a nested
/// function's parameter or the nested function itself, of the same type or not. So is one its
/// `except` and its cleanup name, one it names with type arguments, and one imported by name.
/// Before, the caller's took it: a wrong answer where the types fit, and otherwise an internal
/// error.
#[test]
fn a_with_source_s_own_names_mean_its_own_where_it_s_written_in() -> std::io::Result<()> {
    if !ready() {
        return Ok(());
    }
    prints_in_both_builds("source_names_by_binders", SOURCE_NAMES_BY_BINDERS, "13 5 5 5 5\n")?;
    prints_in_both_builds("source_names_in_cleanups", SOURCE_NAMES_IN_CLEANUPS, "9\nBad()\n[\"cleaned\"]\n")?;
    prints_in_both_builds("source_names_imported", SOURCE_NAMES_IMPORTED, "4 5 5 6\n")?;
    // A random program's shape, which printed `7 7`.
    prints_in_both_builds("source_names_called", SOURCE_NAMES_CALLED, "5 7\n")?;
    // A method and a generator write it in as a function does.
    prints_in_both_builds("source_names_by_callers", SOURCE_NAMES_BY_CALLERS, "15\n5\n7\n")?;
    // A nested function named as the source's function, in sight of the `with`.
    prints_in_both_builds("source_names_by_a_nested_function", SOURCE_NAMES_BY_A_NESTED_FUNCTION, "5\n")?;
    // A function named only where it's written in, and by a loop after it, is still built.
    prints_in_both_builds("source_names_reached", SOURCE_NAMES_REACHED, "5\ntick\ntick\n")?;
    // The block may still assign the caller's name a `ref` parameter's uses are written as, which
    // the source's cleanup reads.
    prints_in_both_builds(
        "source_cleanup_reads_what_the_block_assigns",
        SOURCE_CLEANUP_READS_ASSIGNED,
        "10\n",
    )
}

/// A type a `with` source names as a type, and the `parallel` and `fields` it calls, are its own
/// wherever it's written in, though the caller names something the same: a static method, a
/// generic type's constructor, an enum's case, `is` and what it narrows, a `for ref` over
/// `parallel`, and a loop over `fields`. Before, the build stopped with an internal error (#2039).
#[test]
fn a_with_source_s_types_and_special_forms_mean_its_own_where_it_s_written_in() -> std::io::Result<()> {
    if !ready() {
        return Ok(());
    }
    prints_in_both_builds("source_type_names", SOURCE_TYPE_NAMES, "made 1\nfront\n5\n7\n16\n")?;
    prints_in_both_builds("source_fields", SOURCE_FIELDS, "[\"depth\", \"name\"] 3\n")
}

/// A generator kept in a name in a `with` block whose source has an `except:` reads each name around it
/// as it was when it was made, as it does anywhere. What moves one to where it's used looked for what
/// changes everywhere but in such a block, so it read `limit` and `numbers` after they changed.
#[test]
fn a_generator_kept_in_a_with_block_reads_names_as_they_were() -> std::io::Result<()> {
    if !ready() {
        return Ok(());
    }
    prints_in_both_builds("with_keeps_a_generator", WITH_KEEPS_A_GENERATOR, "12\n15\n1 [2, 3]\nclosed\n")
}

const WITH_KEEPS_A_GENERATOR: &str = r#"def held(n: int, stdout: Stdout) -> with int:
    lend n except:
        stdout.print("undone")
    stdout.print("closed")

def main(stdout: Stdout):
    numbers = [1, 2, 3, 4, 5]
    with held(3, stdout) as given:
        mut limit = given
        stage = (x * limit for x in numbers if x > limit)
        limit = 1
        for x in stage: stdout.print(x)
        mut more = [1, 2]
        later = (x + 1 for x in more)
        more.append(9)
        stdout.print(limit, list(later))
        more.append(limit)
        assert len(more) == 4
"#;

/// A generic source's `T` is what it's called with in every type its body writes: in a `match`'s case,
/// an `except why:`'s block and a function written inside, too. Before, those stopped the build with
/// an internal error, that `T` isn't a type.
#[test]
fn a_generic_source_writes_its_type_in_cases_and_functions_inside() -> std::io::Result<()> {
    if !ready() {
        return Ok(());
    }
    prints_in_both_builds("source_types_inside", SOURCE_TYPES_INSIDE, SOURCE_TYPES_INSIDE_PRINTS)
}

const SOURCE_TYPES_INSIDE: &str = r#"error Bad:
    why: str

def checked[T](item: T, n: int) -> T fails Bad:
    if n > 5: fail Bad(why="big")
    return item

def kept[T](item: T, n: int, stdout: Stdout) -> with list[T] fails Bad:
    def twice(one: T) -> list[T]:
        both: list[T] = [one, one]
        return both
    mut every: list[T] = twice(item)
    match n:
        case 1:
            none: list[T] = []
            every.extend(none)
        case _:
            more: list[T] = [item]
            every.extend(more)
    got = checked(item, n) except why:
        spare: list[T] = [item, item]
        stdout.print(why.why, len(spare))
        item
    every.append(got)
    lend every except:
        gone: list[T] = [item]
        stdout.print("undone", len(gone))

def main(stdout: Stdout) fails Bad:
    with kept("a", 1, stdout)? as given: stdout.print(given)
    with kept(7, 9, stdout)? as given: stdout.print(given)
"#;

const SOURCE_TYPES_INSIDE_PRINTS: &str = "[\"a\", \"a\", \"a\"]\nbig 2\n[7, 7, 7, 7]\n";

/// A source's cleanup reads the caller's `log` where a loop inside the block names `log` again. In a
/// `test`, which holds the block's failure since #2040, the cleanup runs once after the block. In a
/// `main` that doesn't say what it fails with, where nothing holds the failure, the cleanup is
/// written in before the failure, inside the loop, and still reads the caller's. Before, the build
/// stopped with an internal error.
#[test]
fn a_with_source_s_cleanup_written_in_a_test_reads_the_caller_s_names() -> std::io::Result<()> {
    if !ready() {
        return Ok(());
    }
    let dir = folder("source_cleanup_in_a_test")?;
    let program = dir.join("source_cleanup_in_a_test.fen");
    std::fs::write(&program, SOURCE_CLEANUP_IN_A_TEST)?;
    let tested = fennec(&["test", &program.to_string_lossy()], &dir)?;
    std::fs::remove_dir_all(&dir)?;
    let said =
        format!("{}{}", String::from_utf8_lossy(&tested.stdout), String::from_utf8_lossy(&tested.stderr));
    // The cleanup's `assert` holds, so the test fails with what the block failed with.
    assert!(said.contains("the test failed with Bad()"), "{said}");
    assert!(said.contains("0 passed, 1 failed"), "{said}");
    // The same block in a `main` that doesn't say what it fails with, which holds the failure as
    // the test does (#2096).
    let dir = folder("source_cleanup_in_main")?;
    let program = dir.join("source_cleanup_in_main.fen");
    std::fs::write(&program, SOURCE_CLEANUP_IN_MAIN)?;
    let ran = fennec(&["run", &program.to_string_lossy()], &dir)?;
    std::fs::remove_dir_all(&dir)?;
    let said = format!("{}{}", String::from_utf8_lossy(&ran.stdout), String::from_utf8_lossy(&ran.stderr));
    assert!(said.contains("`main` failed: Bad()") && !said.contains("assertion failed"), "{said}");
    Ok(())
}

/// A test holds a failure leaving a `with` block as a function does, so the source's cleanup runs
/// once, after what's inside the block is left: a `for ref` loop's item is written back first, a
/// generator the block loops over is let go first, and one failing partway through still runs it.
/// A test sharing its name with a bench holds its own failure. Before, the cleanup was written in
/// before each failure, inside the loop, or not at all (#2040).
#[test]
fn a_test_holds_a_source_s_failure_as_a_function_does() -> std::io::Result<()> {
    if !ready() {
        return Ok(());
    }
    for (name, source, wanted) in [
        (
            "test_holds_a_ref_item",
            TEST_HOLDS_A_REF_ITEM,
            &["the test failed with Oops(code=11)", "0 passed, 1 failed"][..],
        ),
        (
            "test_and_bench_share_a_name",
            TEST_AND_BENCH_SHARE_A_NAME,
            &["the test failed with Oops(code=1)", "0 passed, 1 failed"][..],
        ),
        (
            "test_holds_generators",
            TEST_HOLDS_GENERATORS,
            &[
                "the test failed with Oops(code=1)",
                "the left side is 0 and the right side is 1",
                "0 passed, 2 failed",
            ][..],
        ),
    ] {
        let dir = folder(name)?;
        let program = dir.join(format!("{name}.fen"));
        std::fs::write(&program, source)?;
        let tested = fennec(&["test", &program.to_string_lossy()], &dir)?;
        std::fs::remove_dir_all(&dir)?;
        let said =
            format!("{}{}", String::from_utf8_lossy(&tested.stdout), String::from_utf8_lossy(&tested.stderr));
        for each in wanted {
            assert!(said.contains(each), "{name}: {said}");
        }
    }
    Ok(())
}

/// A `main` that doesn't say what it fails with, and a bench, hold a failure leaving a `with` block
/// as a test does: the inner generator is let go before the outer source's cleanup, which then sees
/// it closed. Before, the cleanup was written in before the `fail`, inside the loop, and its
/// `assert` failed (#2096). A `fail` written in the held block is reported where it is (#2720).
#[test]
fn a_main_and_a_bench_hold_a_source_s_failure_as_a_test_does() -> std::io::Result<()> {
    if !ready() {
        return Ok(());
    }
    let main = MAIN_AND_BENCH_HOLD_GENERATORS.replace("BLOCK", "def main(stdout: Stdout):");
    let bench = MAIN_AND_BENCH_HOLD_GENERATORS
        .replace("BLOCK", "def main(stdout: Stdout):\n    stdout.print(\"main\")\n\nbench \"held\":");
    for (name, source, command, says) in [
        ("main_holds_generators", main, "run", "`main` failed: Oops(code=1)"),
        ("bench_holds_generators", bench, "bench", "the bench failed with Oops(code=1)"),
    ] {
        let dir = folder(name)?;
        let program = dir.join(format!("{name}.fen"));
        std::fs::write(&program, source)?;
        let ran = fennec(&[command, &program.to_string_lossy()], &dir)?;
        std::fs::remove_dir_all(&dir)?;
        let said =
            format!("{}{}", String::from_utf8_lossy(&ran.stdout), String::from_utf8_lossy(&ran.stderr));
        assert!(said.contains(says), "{name}: {said}");
        assert!(!said.contains("assertion failed"), "{name}: {said}");
    }
    // A `fail` written in a held block, here a `for ref` loop's, fails once the loop's item is
    // written back, either way `main` is written, and it's reported at the `fail`. It was reported
    // at a place past the end of the file, as any function holding a failure reported one (#2720).
    for (name, says) in [("main_holds_a_ref_item", ""), ("main_says_and_holds_a_ref_item", " fails Oops")] {
        let dir = folder(name)?;
        let program = dir.join(format!("{name}.fen"));
        let source = MAIN_HOLDS_A_REF_ITEM.replace("SAYS", says);
        std::fs::write(&program, &source)?;
        let ran = fennec(&["run", &program.to_string_lossy()], &dir)?;
        std::fs::remove_dir_all(&dir)?;
        let said =
            format!("{}{}", String::from_utf8_lossy(&ran.stdout), String::from_utf8_lossy(&ran.stderr));
        assert!(said.contains("cleanup sees [11, 2]"), "{name}: {said}");
        assert!(said.contains("`main` failed: Oops(code=11)"), "{name}: {said}");
        let line = source.lines().position(|line| line.contains("fail Oops")).map_or(0, |at| at + 1);
        let at_the_fail = format!("{name}.fen:{line}:13");
        assert!(said.contains(&at_the_fail), "{name}: {said}");
    }
    Ok(())
}

const MAIN_HOLDS_A_REF_ITEM: &str = r#"error Oops:
    code: int

def tallied(ref numbers: list[int], stdout: Stdout) -> with int:
    lend 1 except:
        stdout.print(f"cleanup sees {numbers}")

def main(stdout: Stdout)SAYS:
    mut numbers = [1, 2]
    with tallied(ref numbers, stdout) as got:
        for ref number in numbers:
            number += 10
            fail Oops(code=number + got * 0)
"#;

const MAIN_AND_BENCH_HOLD_GENERATORS: &str = r#"error Oops:
    code: int

error Shut:
    name: str

struct Door:
    name: str

def opened(name: str, seen: shared list[str]) -> with Door:
    door = Door(name=name)
    lend door except:
        lock seen as now:
            assert len(now) == 1
    lock seen as ref now:
        now.append(name)

def held(name: str, seen: shared list[str]) -> Iterator[int] fails Shut:
    if name == "":
        fail Shut(name=name)
    with opened(name, seen) as door:
        yield 1
        yield len(door.name)

BLOCK
    shared seen = list[str]()
    with opened("outer", seen) as door:
        for step in held("inner", seen)?:
            fail Oops(code=step + len(door.name) * 0)
"#;

const TEST_AND_BENCH_SHARE_A_NAME: &str = r#"error Oops:
    code: int

error Other:
    why: str

def tallied(ref xs: list[int]) -> with int:
    lend 1 except:
        xs.append(0)

def flaky(n: int) -> int fails Other:
    if n < 0:
        fail Other(why="negative")
    return n

def main(stdout: Stdout):
    stdout.print("main")

test "x"():
    mut xs = [1]
    with tallied(ref xs) as got:
        fail Oops(code=got)

bench "x":
    assert flaky(1)? == 1
"#;

const TEST_HOLDS_A_REF_ITEM: &str = r#"error Oops:
    code: int

def tallied(ref xs: list[int]) -> with int:
    lend 1 except:
        assert xs == [11, 2]

def main(stdout: Stdout):
    stdout.print("main")

test "the cleanup sees a for ref item written back"():
    mut xs = [1, 2]
    with tallied(ref xs) as got:
        for ref x in xs:
            x += 10
            fail Oops(code=x + got * 0)
"#;

const TEST_HOLDS_GENERATORS: &str = r#"error Oops:
    code: int

error Shut:
    name: str

struct Door:
    name: str

def opened(name: str, seen: shared list[str]) -> with Door:
    door = Door(name=name)
    lend door except:
        lock seen as now:
            assert len(now) == 1
    lock seen as ref now:
        now.append(name)

def held(name: str, seen: shared list[str]) -> Iterator[int] fails Shut:
    if name == "":
        fail Shut(name=name)
    with opened(name, seen) as door:
        yield 1
        yield 2

def breaking(name: str) -> Iterator[int] fails Shut:
    yield 1
    fail Shut(name=name)

def main(stdout: Stdout):
    stdout.print("main")

test "the inner generator closes before the outer cleanup"():
    shared seen = list[str]()
    with opened("outer", seen) as door:
        for step in held("inner", seen)?:
            fail Oops(code=step)

test "a generator failing mid-loop runs the outer cleanup"():
    shared seen = list[str]()
    with opened("outer", seen) as door:
        for step in breaking("mid")?:
            assert step == 1
"#;

const SOURCE_NAMES_BY_BINDERS: &str = r"enum Kind:
    Slider(total: int)
    Empty

def total() -> int:
    return 5

def opened() -> with int:
    lend total()

def by_loop() -> int:
    mut seen = 0
    for total in [1, 2]:
        with opened() as added:
            seen += total + added
    return seen

def by_parameter(total: () -> int) -> int:
    mut seen = 0
    with opened() as added:
        seen = added
    return seen + total() * 0

def by_case(kind: Kind) -> int:
    match kind:
        case .Slider(total):
            with opened() as added:
                return added + total * 0
        case _:
            return 0

def by_local() -> int:
    total = () => 7
    with opened() as added:
        return added + total() * 0

def by_nested() -> int:
    def inner(total: () -> int) -> int:
        with opened() as added:
            return added + total() * 0
    return inner(() => 7)

def main(stdout: Stdout):
    stdout.print(by_loop(), by_parameter(() => 7), by_case(.Slider(total=3)), by_local(), by_nested())
";

const SOURCE_NAMES_IN_CLEANUPS: &str = r#"error Bad:
    pass

def risky(n: int) -> int fails Bad:
    if n < 0:
        fail Bad()
    return n

def fallback() -> int:
    return 9

def label() -> str:
    return "cleaned"

def opened() -> with int:
    got = risky(-1) except why:
        fallback() + len(f"{why}") * 0
    lend got

def guarded(ref log: list[str]) -> with int:
    lend 1 except:
        log.append(label())

def counted(fallback: () -> int) -> int:
    with opened() as got:
        return got + fallback() * 0

def run(ref log: list[str], label: () -> str) fails Bad:
    with guarded(ref log) as got:
        _ = risky(-got)?
    log.append(label())

def main(stdout: Stdout):
    stdout.print(counted(() => 1))
    mut log = list[str]()
    run(ref log, () => "wrong") except why:
        stdout.print(why)
    stdout.print(log)
"#;

const SOURCE_NAMES_IMPORTED: &str = r"from std import math
from std.math import sqrt

LIMIT = 5

def first[T](items: list[T]) -> T:
    return items[0]

def by_module() -> with int:
    lend int(math.sqrt(16.0))

def by_import() -> with int:
    lend int(sqrt(25.0))

def by_constant() -> with int:
    lend LIMIT

def by_generic() -> with int:
    lend first[int]([6, 7])

def modules(math: int) -> int:
    with by_module() as got:
        return got + math * 0

def imports(sqrt: (float) -> float) -> int:
    with by_import() as got:
        return got + int(sqrt(1.0)) * 0

def constants(LIMIT: int) -> int:
    with by_constant() as got:
        return got + LIMIT * 0

def generics(first: (list[int]) -> int) -> int:
    with by_generic() as got:
        return got + first([1]) * 0

def main(stdout: Stdout):
    stdout.print(modules(1), imports((x) => x), constants(9), generics((xs) => xs[0] + 100))
";

const SOURCE_NAMES_CALLED: &str = r"def total6() -> int:
    return 5

def counted6() -> with int:
    lend total6()

def capturing6(total6: () -> int, stdout: Stdout):
    with counted6() as got:
        stdout.print(got, total6())

def main(stdout: Stdout):
    capturing6(() => 5 + 2, stdout)
";

const SOURCE_NAMES_BY_CALLERS: &str = r"struct Counter:
    base: int

    def counted(self, total: () -> int) -> int:
        with opened() as got:
            return got + self.base + total() * 0

def total() -> int:
    return 5

def opened() -> with int:
    lend total()

def made(total: () -> int) -> Iterator[int]:
    with opened() as got:
        yield got
        yield total()

def main(stdout: Stdout):
    stdout.print(Counter(base=10).counted(() => 7))
    for each in made(() => 7):
        stdout.print(each)
";

const SOURCE_NAMES_BY_A_NESTED_FUNCTION: &str = r"def total() -> int:
    return 5

def opened() -> with int:
    lend total()

def counted() -> int:
    def total() -> int:
        return 7
    with opened() as got:
        return got + total() * 0

def main(stdout: Stdout):
    stdout.print(counted())
";

const SOURCE_NAMES_REACHED: &str = r#"def total() -> int:
    return 5

def opened() -> with int:
    lend total()

def main(stdout: Stdout):
    with opened() as got:
        stdout.print(got)
    for total in range(2):
        stdout.print("tick")
"#;

const SOURCE_CLEANUP_READS_ASSIGNED: &str = r"def tallied(ref total: int) -> with int:
    lend 5 except:
        total = -1

def main(stdout: Stdout):
    mut total = 3
    with tallied(ref total) as got:
        total = got * 2
    stdout.print(total)
";

const SOURCE_TYPE_NAMES: &str = r#"enum Kind:
    Slider(total: int)
    Empty

struct Door:
    name: str

    def made() -> Door:
        return Door(name="made")

struct Gate:
    width: int

struct Box[T]:
    item: T

def door() -> Door:
    return Door(name="front")

def made() -> with str:
    lend Door.made().name

def narrowed(thing: Door | Gate) -> with str:
    mut said = "gate"
    if thing is Door:
        said = thing.name
    lend said

def boxed() -> with int:
    held = Box[int](item=3)
    lend held.item

def cased() -> with int:
    kind = Kind.Slider(total=4)
    mut seen = 0
    match kind:
        case .Slider(total):
            seen = total
        case _:
            seen = 0
    lend seen

def doubled(items: list[int]) -> with int:
    mut kept = items
    for ref item in parallel(kept):
        item *= 2
    lend sum(kept)

def counted(Door: int, Box: int, Kind: int, parallel: int, stdout: Stdout):
    with made() as got:
        stdout.print(got, Door)
    with narrowed(door()) as got:
        stdout.print(got)
    with boxed() as got:
        stdout.print(got + Box)
    with cased() as got:
        stdout.print(got + Kind)
    with doubled([1, 2, 3]) as got:
        stdout.print(got + parallel)

def main(stdout: Stdout):
    counted(Door=1, Box=2, Kind=3, parallel=4, stdout=stdout)
"#;

const SOURCE_FIELDS: &str = r"struct Inner:
    depth: int
    name: str

def named() -> with list[str]:
    mut found = list[str]()
    for field in fields(Inner):
        found.append(field.name)
    lend found

def counted(fields: int, Inner: int, stdout: Stdout):
    with named() as got:
        stdout.print(got, fields + Inner)

def main(stdout: Stdout):
    counted(fields=1, Inner=2, stdout=stdout)
";

const SOURCE_CLEANUP_IN_MAIN: &str = r#"error Bad:
    pass

def risky(n: int) -> int fails Bad:
    if n < 0:
        fail Bad()
    return n

def opened(ref log: list[str]) -> with int:
    lend 1 except:
        assert log == list[str]()
        log.append("cleaned")

def main(stdout: Stdout):
    mut log = list[str]()
    with opened(ref log) as got:
        for log in [["a loop's"]]:
            _ = risky(-got)?
"#;

const SOURCE_CLEANUP_IN_A_TEST: &str = r#"error Bad:
    pass

def risky(n: int) -> int fails Bad:
    if n < 0:
        fail Bad()
    return n

def opened(ref log: list[str]) -> with int:
    lend 1 except:
        assert log == list[str]()
        log.append("cleaned")

def main(stdout: Stdout):
    stdout.print("main")

test "a cleanup written in before a failure reads the caller's log"():
    mut log = list[str]()
    with opened(ref log) as got:
        for log in [["a loop's"]]:
            _ = risky(-got)?
"#;

/// A name a `with` gives, named again inside its block by a nested function's parameter or by a
/// loop inside a case, is that one there, of the same type: not what the source lends. So is a
/// name a source's own nested function's parameter has, where the source has a local of that
/// name. Before, each read the other.
#[test]
fn a_with_s_name_named_again_inside_its_block_is_that_name() -> std::io::Result<()> {
    if !ready() {
        return Ok(());
    }
    prints_in_both_builds("with_named_again", WITH_NAMED_AGAIN, "1\n2\n30 205\n")?;
    // A source that binds a name a function it calls has, in a comprehension, still calls it.
    prints_in_both_builds("with_source_calls_its_own", WITH_SOURCE_CALLS_ITS_OWN, "3\n")?;
    // A source's declaration inside an `except` block is its own, not a caller's `mut` name of
    // that name: before, it changed the caller's.
    prints_in_both_builds("with_source_declares_its_own", WITH_SOURCE_DECLARES_ITS_OWN, "1\n2 1\n")?;
    // A `ref` named like the `with`'s name holds for the rest of the block, as any `ref` does.
    prints_in_both_builds("with_named_by_a_ref", WITH_NAMED_BY_A_REF, "[[7, 8, 5]]\n[4]\n")?;
    // A loop in the block named like the caller's name a source lends is the loop's: the
    // `with`'s name still means the caller's. Before, it read the loop's.
    prints_in_both_builds("with_lends_a_name_named_again", WITH_LENDS_A_NAME_NAMED_AGAIN, "2\n")?;
    // A name a `with` splits what's lent into is the block's own: before, it changed a `mut`
    // name of the caller's of that name.
    prints_in_both_builds("with_split_names_its_own", WITH_SPLIT_NAMES_ITS_OWN, "15\n1\n")
}

const WITH_SPLIT_NAMES_ITS_OWN: &str = r"def pair() -> with (int, int):
    lend (7, 8)

def main(stdout: Stdout):
    mut first = 1
    with pair() as first, second:
        stdout.print(first + second)
    first += 0
    stdout.print(first)
";

const WITH_SOURCE_CALLS_ITS_OWN: &str = r"def total(items: list[int]) -> int:
    return sum(items)

def opened() -> with int:
    groups = [[1, 2], [3]]
    sizes = [len(total) for total in groups]
    lend total(sizes)

def main(stdout: Stdout):
    with opened() as got:
        stdout.print(got)
";

const WITH_SOURCE_DECLARES_ITS_OWN: &str = r#"error Bad:
    pass

def risky(n: int) -> int fails Bad:
    if n < 0:
        fail Bad()
    return n

def opened(ref log: list[str]) -> with int:
    got = risky(-1) except why:
        count = 7
        log.append(f"{why} {count}")
        0
    lend got

def main(stdout: Stdout):
    mut count = 1
    mut log = list[str]()
    with opened(ref log) as n:
        stdout.print(n + count)
    count += 1
    stdout.print(count, len(log))
"#;

const WITH_NAMED_BY_A_REF: &str = r"def opened(ref sizes: list[int]) -> with list[int]:
    kept = [1, 2, 3, 4]
    lend kept
    sizes.append(len(kept))

def main(stdout: Stdout):
    mut grid = [[7, 8]]
    mut sizes = list[int]()
    with opened(ref sizes) as row:
        ref row = grid[0]
        row.append(5)
    stdout.print(grid)
    stdout.print(sizes)
";

const WITH_LENDS_A_NAME_NAMED_AGAIN: &str = r"def opened(ref buf: list[int]) -> with list[int]:
    lend buf

def main(stdout: Stdout):
    mut data = [1, 2]
    with opened(ref data) as row:
        for data in [[7, 8, 9]]:
            stdout.print(len(row))
";

const WITH_NAMED_AGAIN: &str = r"def opened() -> with int:
    value = 5
    def doubled(value: int) -> int:
        return value * 2
    lend value + doubled(100)

def main(stdout: Stdout):
    mode = 0
    with opened() as added:
        def tripled(added: int) -> int:
            return added * 3
        match mode:
            case 0:
                for added in [1, 2]:
                    stdout.print(added)
            case _:
                pass
        stdout.print(tripled(10), added)
";

/// A comprehension replacing the list it goes through, which is done in place when it can be:
/// the same answers whatever else holds the list, and whatever its items hold.
const REPLACING_ITS_SOURCE: &str = r#"struct Unit:
    name: str
    hp: int
    tags: list[int]

def hurt(unit: Unit, by: int) -> Unit:
    return Unit(unit.name, unit.hp - by, unit.tags)

def renamed(unit: Unit) -> Unit:
    return Unit(unit.name + "!", unit.hp, [unit.hp, len(unit.tags)])

struct Crowd:
    numbers: list[int]
    by: int
    units: list[Unit]

    def size(self) -> int:
        return len(self.numbers)

    def step(ref self):
        self.numbers = [number - self.by for number in self.numbers]

struct Outer:
    crowd: Crowd

struct Ruled:
    numbers: list[int] where len(numbers) > 0

def doubled(ref numbers: list[int]):
    numbers = [number * 2 for number in numbers]

def main(stdout: Stdout):
    mut numbers = [1, 2, 3]
    numbers = [number * 2 for number in numbers]
    stdout.print(numbers)
    other = numbers
    numbers = [number + 1 for number in numbers]
    stdout.print(numbers, other)
    doubled(ref numbers)
    stdout.print(numbers, other)

    mut words = ["a", "é", "a much longer word than fits in a header"]
    held = words
    first = words[0]
    words = [word + "!" for word in words]
    stdout.print(words, held, first)
    words = [word for word in words]
    words = ["same" for word in words]
    stdout.print(words, held)

    mut units = [Unit("a", 1, [1]), Unit("b", 2, [2, 3])]
    kept = units
    tags = units[1].tags
    units = [hurt(unit, 1) for unit in units]
    stdout.print(units[0].hp, units[1].hp, kept[0].hp, kept[1].hp, tags)
    units = [renamed(unit) for unit in units]
    stdout.print(units[0].name, units[1].tags, kept[1].tags, tags)

    mut grids = [[1, 2], [3]]
    row = grids[0]
    grids = [[cell * 2 for cell in cells] for cells in grids]
    stdout.print(grids, row)

    # What's worked out reads the list, so it sees it as it was before.
    mut seen = [1, 2, 3]
    seen = [number + seen[0] + len(seen) for number in seen]
    stdout.print(seen)
    mut first_last = [1, 2, 3]
    first_last = [first_last[-1] for number in first_last]
    stdout.print(first_last)
    reader = [10, 20]
    mut reading = [1, 2]
    reading = [number + reader[0] for number in reading]
    stdout.print(reading)

    # A field's list, reading the struct's other fields, and not this one.
    mut crowd = Crowd([1, 2, 3], 10, [Unit("a", 1, [1])])
    before = crowd.numbers
    crowd.numbers = [number * crowd.by for number in crowd.numbers]
    stdout.print(crowd.numbers, before)
    crowd.numbers = [number + crowd.numbers[0] for number in crowd.numbers]
    stdout.print(crowd.numbers)
    crowd.numbers = [number + crowd.size() for number in crowd.numbers]
    stdout.print(crowd.numbers)
    crowd.step()
    stdout.print(crowd.numbers)
    crowd.units = [hurt(unit, crowd.by) for unit in crowd.units]
    stdout.print(crowd.units[0].hp)
    mut outer = Outer(crowd)
    outer.crowd.numbers = [number + 1 for number in outer.crowd.numbers]
    stdout.print(outer.crowd.numbers, crowd.numbers)
    mut ruled = Ruled([3, 1, 2])
    ruled.numbers = [number + 10 for number in ruled.numbers]
    stdout.print(ruled.numbers)

    # Not the same size, or another type: a new list.
    mut some = [1, 2, 3, 4]
    some = [number for number in some if number % 2 == 0]
    stdout.print(some)
    mut pairs = [1, 2]
    mut texts = [str(number) for number in pairs]
    texts = [text + "x" for text in texts]
    stdout.print(texts, pairs)

    # None to go through, and one that fails part of the way along.
    mut empty: list[int] = []
    empty = [number + 1 for number in empty]
    stdout.print(empty)
    mut failing = [1, 0, 3]
    stdout.print("before")
    failing = [10 // number for number in failing]
    stdout.print(failing)
"#;

#[test]
fn a_comprehension_replacing_its_source_says_what_a_new_list_would() -> std::io::Result<()> {
    if !ready() {
        return Ok(());
    }
    same_as_expected_in_both_builds("replacing_its_source", REPLACING_ITS_SOURCE)
}

#[test]
fn a_comprehension_replacing_its_source_makes_no_second_list() -> std::io::Result<()> {
    if !ready() {
        return Ok(());
    }
    let source = "def main(stdout: Stdout):\n    mut numbers = [n for n in range(1000)]\n    for _ in range(100):\n        numbers = [(number * 3 + 1) % 1000 for number in numbers]\n    stdout.print(numbers[10])\n";
    let counts = counts_of("replacing_alone", source)?;
    assert_eq!(count(&counts, "allocations"), Some(1), "{counts}");
    let shared = "def main(stdout: Stdout):\n    mut numbers = [n for n in range(1000)]\n    other = numbers\n    numbers = [number + 1 for number in numbers]\n    stdout.print(numbers[10], other[10])\n";
    let counts = counts_of("replacing_shared", shared)?;
    assert!(count(&counts, "allocations") <= Some(2), "{counts}");
    Ok(())
}

/// A source's `else:` whose `x = f()?` fails: the block's own failure is the one that leaves,
/// carrying the cleanup's as a note, and the rest of the cleanup is skipped.
#[test]
fn a_cleanups_failing_assignment_is_a_note_on_the_blocks_failure() -> std::io::Result<()> {
    if !ready() {
        return Ok(());
    }
    let printed = printed_by(
        "cleanup_assignment_noted",
        r#"error Shut:
    name: str

error Other:
    why: str

def closed(name: str) -> int fails Shut:
    fail Shut(name=name)

def opened(name: str, stdout: Stdout) -> with str fails Shut:
    lend name except:
        n = closed(name)?
        stdout.print("not here", n)

def used(stdout: Stdout) fails Shut | Other:
    with opened("door", stdout)? as door:
        fail Other(why="in the block")

def main(stdout: Stdout):
    used(stdout) except why:
        stdout.print("failed", why, why.notes())
        return
    stdout.print("worked")
"#,
    )?;
    assert_eq!(printed, "failed Other(why=\"in the block\") [\"Shut(name=\\\"door\\\")\"]\n");
    Ok(())
}

/// A failure can leave a `with` block from inside what it calls: from a generator, whether it's
/// read through a name, looped over or summed, or from a round of a `parallel` loop. Each runs the
/// source's `else:` once, a `ref` case still puts back what it changed, and what a failing
/// cleanup says goes on the failure as a note.
#[test]
fn a_failure_from_inside_what_a_block_calls_runs_its_cleanup() -> std::io::Result<()> {
    if !ready() {
        return Ok(());
    }
    let printed = printed_by("failure_inside_a_block", FAILURE_INSIDE_A_BLOCK)?;
    assert_eq!(
        printed,
        "open\nopen\nclosed\nclosed\n7\n\
         open\n7\n8\ncleanup ran\nfailed 2 []\n\
         open\n7\n8\ncleanup ran\nfailed 2 []\n\
         open\ncleanup ran\nfailed 2 []\n\
         open\nopen\n14\n15\ncleanup ran\ncleanup ran\nfailed 2 []\n\
         open\ncleanup ran\nfailed 3 []\n\
         failed 2 [\"Boom(at=99)\"]\n\
         failed 2 [] 2\n"
    );
    Ok(())
}

const FAILURE_INSIDE_A_BLOCK: &str = "error Boom:
    at: int

def numbers(limit: int) -> Iterator[int] fails Boom:
    for at in range(limit):
        if at == 2:
            fail Boom(at=at)
        yield at

def opened(stdout: Stdout) -> with int fails Boom:
    stdout.print(\"open\")
    lend 7 except:
        stdout.print(\"cleanup ran\")
    stdout.print(\"closed\")

def through_a_name(stdout: Stdout) fails Boom:
    with opened(stdout)? as held:
        items = numbers(5)?
        for each in items:
            stdout.print(each + held)

def looped(stdout: Stdout) fails Boom:
    with opened(stdout)? as held:
        for each in numbers(5)?:
            stdout.print(each + held)

def summed(stdout: Stdout) fails Boom:
    with opened(stdout)? as held:
        stdout.print(sum(numbers(5)?) + held)

def nested(stdout: Stdout) fails Boom:
    with opened(stdout)? as first:
        with opened(stdout)? as second:
            for each in numbers(5)?:
                stdout.print(each + first + second)

def check(item: int) -> int fails Boom:
    if item == 3:
        fail Boom(at=item)
    return item

def rounds(stdout: Stdout) fails Boom:
    items = [1, 2, 3, 4]
    with opened(stdout)? as held:
        for item in parallel(items):
            _ = check(item)?
        stdout.print(held)

enum Kind:
    Button(clicks: int)
    Label

def clicks_of(kind: Kind) -> int:
    return match kind:
        case .Button(clicks):
            clicks
        case .Label:
            0

def put_back(ref kind: Kind) fails Boom:
    match kind:
        case .Button(ref clicks):
            clicks += 1
            _ = sum(numbers(5)?)
        case .Label:
            pass

def closing_fails() -> with int fails Boom:
    lend 1 except:
        fail Boom(at=99)

def noted(stdout: Stdout) fails Boom:
    with closing_fails()? as held:
        stdout.print(sum(numbers(5)?) + held)

def inner_returns(stdout: Stdout) -> int fails Boom:
    with opened(stdout)? as first:
        with opened(stdout)? as second:
            if first == second:
                return first
    return 0

## The run numbered `run`, passing its failure up.
def ran(stdout: Stdout, run: int) fails Boom:
    match run:
        case 0:
            through_a_name(stdout)?
        case 1:
            looped(stdout)?
        case 2:
            summed(stdout)?
        case 3:
            nested(stdout)?
        case 4:
            rounds(stdout)?
        case _:
            noted(stdout)?

def main(stdout: Stdout):
    value = inner_returns(stdout) except problem:
        problem.at
    stdout.print(value)
    for run in [0, 1, 2, 3, 4, 6]:
        ran(stdout, run) except problem:
            stdout.print(\"failed\", problem.at, problem.notes())
            continue
        stdout.print(\"no failure\")
    mut kind = Kind.Button(clicks=1)
    put_back(ref kind) except problem:
        stdout.print(\"failed\", problem.at, problem.notes(), clicks_of(kind))
        return
    stdout.print(\"no failure\")
";

/// would without the block.
#[test]
fn a_question_mark_inside_an_expression_in_a_with_block_runs_its_cleanup() -> std::io::Result<()> {
    if !ready() {
        return Ok(());
    }
    prints_in_both_builds(
        "with_inner_question_marks",
        include_str!("../fixtures/with_inner_question_marks.fen"),
        include_str!("../fixtures/with_inner_question_marks.out"),
    )
}

/// crash). The ways out from inside an `else` once ran neither, so a file or a channel stayed open.
#[test]
fn every_way_out_of_a_with_block_runs_its_cleanup() -> std::io::Result<()> {
    if !ready() {
        return Ok(());
    }
    let dir = folder("with_every_way_out")?;
    let program = dir.join("ways.fen");
    std::fs::write(&program, include_str!("../fixtures/with_every_way_out.fen"))?;
    let (program, output) = (program.to_string_lossy().into_owned(), dir.join("ways"));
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
            "  ended else return\n-1\n  ended else return in a line\n-2\n  failed else fail\n-10\n  failed else as\n-11\n  ended continue 0\n  ended continue 1\n  ended continue 2\n  ended break 0\n  ended break 1\n  ended break 2\n1\n  failed ? on a line\n-12\n  failed ? kept\n-13\n  failed ? in an expression\n-14\n  ended return in an if\n7\n  ended return in a match\n8\n  failed fail in an if\n-15\n  ended inner, else return\n  ended outer, else return\n-3\n  failed inner, else fail\n  failed outer, else fail\n-16\n  failed inner, ?\n  failed outer, ?\n-17\n  ended inner 0, else break\n  ended outer 0, else break\n  ended inner 1, else break\n  ended outer 1, else break\n  ended inner 2, else break\n  ended outer 2, else break\n2\n  failed inner, crash\n  failed outer, crash\n",
            "{how:?}: {err}"
        );
        // The last way out is a crash, through both its blocks' `lend x except:`.
        assert!(!ran.status.success(), "{how:?}");
        assert!(err.contains("index 2 is out of range for length 1"), "{how:?}: {err}");
    }
    std::fs::remove_dir_all(&dir)?;
    Ok(())
}

/// A crash in a `with` block runs its sources' `lend x except:` cleanups on the way out, innermost
/// first, and only those whose blocks haven't ended. A cleanup's own calls run as normal while the
/// crash waits, and a cleanup that crashes too is said, with the first crash the one that ends
/// the program.
#[test]
fn a_crash_runs_the_cleanups_of_the_blocks_it_leaves() -> std::io::Result<()> {
    if !ready() {
        return Ok(());
    }
    let source = r#"def lent(stdout: Stdout, name: str) -> with int:
    lend 1 except:
        stdout.print(f"cleanup {name}")
    stdout.print(f"done {name}")

def breaks(stdout: Stdout) -> with int:
    lend 0 except:
        stdout.print("cleanup that crashes")
        xs = [0]
        stdout.print(xs[7])

def main(stdout: Stdout):
    with lent(stdout, "ended") as first:
        stdout.print("first", first)
    with lent(stdout, "outer") as a:
        with breaks(stdout) as broken:
            with lent(stdout, "inner") as b:
                stdout.print("in")
                xs = [1]
                stdout.print(xs[a + b + broken])
"#;
    let dir = folder("crash_cleanups")?;
    let program = dir.join("crash_cleanups.fen");
    std::fs::write(&program, source)?;
    let (program, output) = (program.to_string_lossy().into_owned(), dir.join("crash_cleanups"));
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
        let (out, err) = (String::from_utf8_lossy(&ran.stdout), String::from_utf8_lossy(&ran.stderr));
        assert_eq!(
            out, "first 1\ndone ended\nin\ncleanup inner\ncleanup that crashes\ncleanup outer\n",
            "{how:?}: {err}"
        );
        assert!(!ran.status.success(), "{how:?}");
        assert!(
            err.contains("index 7 is out of range for length 1 (while cleaning up after a crash)"),
            "{err}"
        );
        assert!(err.contains("index 2 is out of range for length 1"), "{err}");
    }
    std::fs::remove_dir_all(&dir)?;
    Ok(())
}

/// A crash in a generator after a `yield` runs the `lend x except:` of each `with` source whose
/// block is open there, innermost first. What marks a cleanup to run is the resume's own, and the
/// generator went on from its `yield` in a later resume, which once started with none marked, so
/// neither cleanup ran.
#[test]
fn a_crash_in_a_generator_after_a_yield_runs_its_open_blocks_cleanups() -> std::io::Result<()> {
    if !ready() {
        return Ok(());
    }
    let source = r#"
def lent(stdout: Stdout, name: str) -> with int:
    lend 1 except:
        stdout.print(f"cleanup {name}")
    stdout.print(f"done {name}")

def counted(stdout: Stdout, crash_at: int) -> Iterator[int]:
    with lent(stdout, "outer") as outer:
        stdout.print("outer open")
        with lent(stdout, "inner") as inner:
            xs = [10, 20, 30]
            for at in range(crash_at + 1):
                yield xs[at] + outer + inner

def main(stdout: Stdout):
    for got in counted(stdout, crash_at=2):
        stdout.print(got)
    for got in counted(stdout, crash_at=3):
        stdout.print(got)
"#;
    let dir = folder("generator_crash_cleanups")?;
    let program = dir.join("counted.fen");
    std::fs::write(&program, source)?;
    let (program, output) = (program.to_string_lossy().into_owned(), dir.join("counted"));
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
        let (out, err) = (String::from_utf8_lossy(&ran.stdout), String::from_utf8_lossy(&ran.stderr));
        assert_eq!(
            out,
            "outer open\n12\n22\n32\ndone inner\ndone outer\nouter open\n12\n22\n32\ncleanup inner\ncleanup outer\n",
            "{how:?}: {err}"
        );
        assert!(!ran.status.success(), "{how:?}");
        assert!(err.contains("index 3 is out of range for length 3"), "{err}");
    }
    std::fs::remove_dir_all(&dir)?;
    Ok(())
}

/// A crash runs a cleanup with a `?` in it, wherever the `?` is, and stops it where one fails: a
/// line of its own, a value kept, one deeper in a line, and a `fail` in a loop each end it, with the
/// rest skipped, and its failure said under the crash as a note, while a `?` in a function written
/// there passes up from that function. A cleanup with any of these once didn't run at all.
#[test]
fn a_crash_runs_a_cleanup_with_a_question_mark_until_one_fails() -> std::io::Result<()> {
    if !ready() {
        return Ok(());
    }
    let dir = folder("crash_cleanup_question_marks")?;
    let program = dir.join("cleanup.fen");
    std::fs::write(&program, include_str!("../fixtures/crash_cleanup_question_marks.fen"))?;
    let (program, output) = (program.to_string_lossy().into_owned(), dir.join("cleanup"));
    let output = output.to_string_lossy().into_owned();
    // What each crash's cleanup prints, and the failure that ended it, if one did.
    let wanted = [
        ("1", "cleanup 1\nkept 1\ndeeper 1\n", Some("Refused(code=1)")),
        ("3", "cleanup 3\nkept 3\ndeeper 3\ninner 3\nended 3\n", None),
        ("4", "cleanup 4\nkept 4\ndeeper 4\ninner 4\n", Some("Refused(code=4)")),
        ("7", "cleanup 7\nkept 7\ndeeper 7\ninner -1\n", Some("Refused(code=7)")),
        ("12", "cleanup 12\nkept 12\n", Some("Refused(code=12)")),
        ("25", "cleanup 25\n", Some("Refused(code=25)")),
    ];
    for how in [&[][..], &["--release"][..]] {
        let args: Vec<&str> = ["build"]
            .into_iter()
            .chain(how.iter().copied())
            .chain([program.as_str(), "-o", &output])
            .collect();
        let built = fennec(&args, &dir)?;
        assert!(built.status.success(), "{}", String::from_utf8_lossy(&built.stderr));
        for (code, out, failed) in wanted {
            let ran = Command::new(&output).arg(code).output_within()?;
            let err = String::from_utf8_lossy(&ran.stderr);
            assert_eq!(String::from_utf8_lossy(&ran.stdout), out, "{how:?} {code}: {err}");
            assert!(!ran.status.success(), "{how:?} {code}");
            assert!(err.contains(&format!("index {code} is out of range for length 1")), "{err}");
            // A failure is a note under the crash's message, on the line after it.
            let crashed = format!("error: index {code} is out of range for length 1\n");
            let noted = failed.map(|failure| format!("{crashed}note: the cleanup failed: {failure}\n"));
            assert!(err.contains(noted.as_deref().unwrap_or(&crashed)), "{how:?} {code}: {err}");
            assert_eq!(err.matches("note: ").count(), usize::from(failed.is_some()), "{how:?} {code}: {err}");
        }
    }
    std::fs::remove_dir_all(&dir)?;
    Ok(())
}

/// A crash's cleanup whose own failure passes from an `else as` block or through `? from`, with a
/// function written inside a case of a `match` whose `?` stays its own: each ends the cleanup where
/// it fails, noted under the crash, and one that crashes too has nothing noted. A `fail` in such a
/// block, or a function's `?` taken as the cleanup's, once made the cleanup's rewrite an internal
/// error.
#[test]
fn a_crash_s_cleanup_ends_where_an_else_as_block_or_a_question_mark_from_fails() -> std::io::Result<()> {
    if !ready() {
        return Ok(());
    }
    let dir = folder("crash_cleanup_shapes")?;
    let program = dir.join("shapes.fen");
    std::fs::write(&program, include_str!("../fixtures/crash_cleanup_shapes.fen"))?;
    let (program, output) = (program.to_string_lossy().into_owned(), dir.join("shapes"));
    let output = output.to_string_lossy().into_owned();
    // What each crash's cleanup prints, and the note under the crash, if any.
    let wanted = [
        ("25", "cleanup 25\n", Some("Wrapped(why=\"Refused(code=25)\")")),
        ("6", "cleanup 6\nkept 6\ninner -1\nended 6\n", None),
        ("12", "cleanup 12\nkept 12\ninner -1\n", Some("Wrapped(why=\"too big\")")),
        ("4", "cleanup 4\nkept 4\nother\nended 4\n", None),
        ("7", "cleanup 7\n", None),
    ];
    for how in [&[][..], &["--release"][..]] {
        let args: Vec<&str> = ["build"]
            .into_iter()
            .chain(how.iter().copied())
            .chain([program.as_str(), "-o", &output])
            .collect();
        let built = fennec(&args, &dir)?;
        assert!(built.status.success(), "{}", String::from_utf8_lossy(&built.stderr));
        for (code, out, failed) in wanted {
            let ran = Command::new(&output).arg(code).output_within()?;
            let err = String::from_utf8_lossy(&ran.stderr);
            assert_eq!(String::from_utf8_lossy(&ran.stdout), out, "{how:?} {code}: {err}");
            assert!(!ran.status.success(), "{how:?} {code}");
            let crashed = format!("error: index {code} is out of range for length 1\n");
            let noted = failed.map(|failure| format!("{crashed}note: the cleanup failed: {failure}\n"));
            assert!(err.contains(noted.as_deref().unwrap_or(&crashed)), "{how:?} {code}: {err}");
            assert_eq!(err.matches("note: ").count(), usize::from(failed.is_some()), "{how:?} {code}: {err}");
            // A cleanup that crashes too gives back nothing to note, and its crash is said apart.
            let again = "index 7 is out of range for length 2 (while cleaning up after a crash)";
            assert_eq!(err.contains(again), code == "7", "{how:?} {code}: {err}");
        }
    }
    std::fs::remove_dir_all(&dir)?;
    Ok(())
}

/// A source's `except:` cleanup holding a `with launch`, a source whose block's end fails, a
/// `lock`, a `parallel` sum or a `?` in a comprehension builds, and runs as it's written when the
/// caller's block crashes. A failure out of it, from the inner source's end or the comprehension,
/// ends it and is noted under the crash. Before, a `with launch` there stopped the compiler, the
/// inner source's failure was noted as `False`, and a `?` in a comprehension left the whole
/// cleanup out. When the block fails instead, each cleanup runs, and a `?` that isn't
/// `x = f()?` still passes its failure up in place of the block's, as docs/language.md says.
#[test]
fn a_crash_runs_a_cleanup_as_its_written_whatever_is_in_it() -> std::io::Result<()> {
    if !ready() || !crate::executables::threads_runtime_built() {
        return Ok(());
    }
    let dir = folder("crash_cleanup_as_written")?;
    let program = dir.join("written.fen");
    std::fs::write(&program, include_str!("../fixtures/crash_cleanup_as_written.fen"))?;
    let (program, output) = (program.to_string_lossy().into_owned(), dir.join("written"));
    let output = output.to_string_lossy().into_owned();
    let block_failed = "Shut(why=\"the block failed\")";
    // Each case: what its cleanup prints, the failure noted under a crash, and the failure `main`
    // says when the block fails.
    let wanted = [
        ("1", "cleanup 1\ntask ran\ncleanup done 1\n", None, block_failed),
        (
            "2",
            "cleanup 2\ninside 1\nguard closing\n",
            Some("Shut(why=\"closing failed\")"),
            "Shut(why=\"closing failed\")",
        ),
        ("3", "cleanup 3\ntotal 10\ncleanup done 3\n", None, block_failed),
        ("4", "cleanup 4\nsum 12\ncleanup done 4\n", None, block_failed),
        ("5", "cleanup 5\n", Some("Shut(why=\"2 over 1\")"), "Shut(why=\"2 over 1\")"),
    ];
    for how in [&[][..], &["--release"][..]] {
        let args: Vec<&str> = ["build"]
            .into_iter()
            .chain(how.iter().copied())
            .chain([program.as_str(), "-o", &output])
            .collect();
        let built = fennec(&args, &dir)?;
        assert!(built.status.success(), "{}", String::from_utf8_lossy(&built.stderr));
        for (which, out, noted, failed) in wanted {
            let ran = Command::new(&output).args([which, "crash"]).output_within()?;
            let err = String::from_utf8_lossy(&ran.stderr);
            assert_eq!(String::from_utf8_lossy(&ran.stdout), out, "{how:?} {which} crash: {err}");
            assert!(!ran.status.success(), "{how:?} {which} crash");
            let crashed = format!("error: index {which} is out of range for length 1\n");
            let said = noted.map(|failure| format!("{crashed}note: the cleanup failed: {failure}\n"));
            assert!(err.contains(said.as_deref().unwrap_or(&crashed)), "{how:?} {which} crash: {err}");
            assert_eq!(
                err.matches("note: ").count(),
                usize::from(noted.is_some()),
                "{how:?} {which} crash: {err}"
            );
            let ran = Command::new(&output).args([which, "fail"]).output_within()?;
            let err = String::from_utf8_lossy(&ran.stderr);
            assert_eq!(String::from_utf8_lossy(&ran.stdout), out, "{how:?} {which} fail: {err}");
            assert!(
                err.contains(&format!("error: `main` failed: {failed}\n")),
                "{how:?} {which} fail: {err}"
            );
        }
    }
    std::fs::remove_dir_all(&dir)?;
    Ok(())
}

/// A crash's cleanup with a `?` inside a comprehension runs, as it's written: the cleanup is a
/// function of its own, which the `?` passes up from. Before, the cleanup's rewrite couldn't end
/// it from inside a comprehension, and a crash left the whole cleanup out.
#[test]
fn a_crash_s_cleanup_with_a_question_mark_in_a_comprehension_runs() -> std::io::Result<()> {
    if !ready() {
        return Ok(());
    }
    let source = "error Refused:\n    code: int\n\ndef capped(n: int, limit: int) -> int fails Refused:\n    if n > limit:\n        fail Refused(code=n)\n    return n\n\ndef guarded(code: int, stdout: Stdout) -> with int fails Refused:\n    lend code except:\n        stdout.print(\"cleanup\", code)\n        kept = [capped(step, limit=code)? for step in range(3)]\n        stdout.print(\"kept\", len(kept))\n    stdout.print(\"released\", code)\n\ndef crashes(code: int, stdout: Stdout) fails Refused:\n    with guarded(code, stdout)? as held:\n        values = [1]\n        stdout.print(values[held])\n\ndef main(stdout: Stdout):\n    crashes(4, stdout) except Refused():\n        stdout.print(\"failed\")\n";
    let dir = folder("crash_cleanup_comprehension")?;
    let program = dir.join("comprehension.fen");
    std::fs::write(&program, source)?;
    let output = dir.join("comprehension").to_string_lossy().into_owned();
    let built = fennec(&["build", &program.to_string_lossy(), "-o", &output], &dir)?;
    assert!(built.status.success(), "{}", String::from_utf8_lossy(&built.stderr));
    let ran = Command::new(&output).output_within()?;
    let err = String::from_utf8_lossy(&ran.stderr);
    assert_eq!(String::from_utf8_lossy(&ran.stdout), "cleanup 4\nkept 3\n", "{err}");
    assert!(err.contains("index 4 is out of range for length 1"), "{err}");
    std::fs::remove_dir_all(&dir)?;
    Ok(())
}

/// A program's own source with a call that leaves out a default, written in twice: each copy
/// takes the default once, and so does the source it's written from.
#[test]
fn a_default_left_out_in_a_source_written_in_twice_is_given_once() -> std::io::Result<()> {
    if !ready() {
        return Ok(());
    }
    assert_eq!(
        printed_by(
            "default_given_once",
            r"struct Counter:
    start: int

    def opened(self) -> with int:
        lend added(self.start)

def added(n: int, more = 1) -> int:
    return n + more

def main(stdout: Stdout):
    counter = Counter(start=1)
    with counter.opened() as first:
        with counter.opened() as second:
            stdout.print(first + second)
"
        )?,
        "4\n"
    );
    Ok(())
}

/// A `with` source written in twice in one function, its union parameter given a different member
/// each time, takes each copy's own: each copy is lowered with the types found for its own spans.
/// Before, both took the last copy's member, which printed `gate gate` one way round, and the
/// other way round read a `Gate` as a `Door` and crashed (#2056). A source written into another
/// written in twice does the same.
#[test]
fn a_source_written_in_twice_gives_each_copy_its_own_union_member() -> std::io::Result<()> {
    if !ready() {
        return Ok(());
    }
    prints_in_both_builds(
        "source_twice_union",
        SOURCE_TWICE_UNION,
        "front gate\ngate front\ngate front | back gate\n",
    )
}

const SOURCE_TWICE_UNION: &str = r#"struct Door:
    name: str

struct Gate:
    width: int

def narrowed(thing: Door | Gate) -> with str:
    mut said = "gate"
    if thing is Door:
        said = thing.name
    lend said

def door_first() -> str:
    mut seen = ""
    with narrowed(Door(name="front")) as got:
        seen = got
    with narrowed(Gate(width=2)) as got:
        seen = seen + " " + got
    return seen

def gate_first() -> str:
    mut seen = ""
    with narrowed(Gate(width=2)) as got:
        seen = got
    with narrowed(Door(name="front")) as got:
        seen = seen + " " + got
    return seen

def twice(first: Door | Gate, second: Door | Gate) -> with str:
    mut seen = ""
    with narrowed(first) as got:
        seen = got
    with narrowed(second) as got:
        seen = seen + " " + got
    lend seen

def nested() -> str:
    mut seen = ""
    with twice(Gate(width=1), second=Door(name="front")) as got:
        seen = got
    with twice(Door(name="back"), second=Gate(width=2)) as got:
        seen = seen + " | " + got
    return seen

def main(stdout: Stdout):
    stdout.print(door_first())
    stdout.print(gate_first())
    stdout.print(nested())
"#;

/// A source with an `else:` around a block holding a source that opens another: the one written
/// in last is written in first, so the outer `else:` runs when the innermost fails opening, and
/// each `with` stays a `with` until it's written in.
#[test]
fn a_source_around_one_that_opens_another_writes_the_innermost_in_first() -> std::io::Result<()> {
    if !ready() {
        return Ok(());
    }
    let printed = printed_by(
        "innermost_first",
        r#"error Boom:
    at: int

def inner(n: int, stdout: Stdout) -> with int fails Boom:
    if n < 0: fail Boom(at=n)
    lend n
    stdout.print("inner closed")

def middle(n: int, stdout: Stdout) -> with int fails Boom:
    with inner(n, stdout)? as got:
        lend got + 1
    stdout.print("middle closed")

def outer(n: int, stdout: Stdout) -> with int fails Boom:
    lend n except:
        stdout.print("outer's cleanup")
    stdout.print("outer closed")

def used(n: int, stdout: Stdout) fails Boom:
    with outer(n, stdout)? as a:
        with middle(a, stdout)? as b:
            stdout.print("got", b)

def main(stdout: Stdout):
    for n in [1, -1]:
        _ = used(n, stdout) except why:
            stdout.print("failed", why)
            continue
        stdout.print("worked")
"#,
    )?;
    assert_eq!(
        printed,
        "got 2\ninner closed\nmiddle closed\nouter closed\nworked\nouter's cleanup\nfailed Boom(at=-1)\n"
    );
    Ok(())
}

/// A source written in at three levels of one block, each copy with a `?` on a line that names
/// what it gives, keeps each copy's names apart.
#[test]
fn one_source_twice_in_a_block_builds_natively() -> std::io::Result<()> {
    if !ready() {
        return Ok(());
    }
    let printed = printed_by(
        "source_twice",
        "error Boom:
    pass

struct Conn:
    n: int

    def made(self, n: int) -> int fails Boom:
        if n < 0:
            fail Boom()
        return n + self.n

    def opened(self, n: int) -> with int fails Boom:
        got = self.made(n)?
        lend got except:
            pass

def main(stdout: Stdout) fails Boom:
    conn = Conn(n=0)
    with conn.opened(0)? as outer:
        with conn.opened(1)? as first:
            with conn.opened(2)? as second:
                stdout.print(outer + first + second)
",
    )?;
    assert_eq!(printed, "3\n");
    Ok(())
}

/// A source wrapping another says only its own error when the other fails with it: the failure
/// is replaced inside the source, and the wrapper passes it up with `?`, while opening, as here,
/// or while finishing.
#[test]
fn a_with_else_fail_gives_its_own_failure_natively() -> std::io::Result<()> {
    if !ready() {
        return Ok(());
    }
    let printed = printed_by(
        "with_else_fail",
        "error Second:
    Lost(why: str)

def inner(fine: bool) -> with int fails Second:
    if not fine: fail .Lost(why=\"outer\")
    lend 1 except:
        pass

def outer(fine: bool) -> with int fails Second:
    with inner(fine)? as held:
        lend held + 1 except:
            pass

def main(stdout: Stdout):
    for fine in [True, False]:
        _ = used(fine, stdout) except problem:
            stdout.print(\"failed\", problem)
            continue
        stdout.print(\"worked\")

def used(fine: bool, stdout: Stdout) fails Second:
    with outer(fine)? as value:
        stdout.print(value)
",
    )?;
    assert_eq!(printed, "2\nworked\nfailed Second.Lost(why=\"outer\")\n");
    Ok(())
}

/// A generic function calling a `with` source its interface gives, `db.transaction()` for
/// `D: Database`, runs the source of the type it's called with: a copy of it is made for each
/// type, once each, through another generic function, with the type written in brackets, and for
/// a parameter typed by the interface itself.
#[test]
fn an_interface_source_in_a_generic_runs_each_types_own_natively() -> std::io::Result<()> {
    if !ready() {
        return Ok(());
    }
    prints_in_both_builds(
        "interface_source",
        r#"error Nope:
    why: str

struct Transaction:
    log: str

interface Database:
    def run(self, text: str) -> int fails Nope
    def transaction(self) -> with Transaction fails Nope

struct Lite:
    name: str

    def run(self, text: str) -> int fails Nope:
        return len(text)

    def transaction(self) -> with Transaction fails Nope:
        lend Transaction(log="lite") except:
            pass

struct Postgres:
    host: str

    def run(self, text: str) -> int fails Nope:
        return len(text) * 2

    def transaction(self) -> with Transaction fails Nope:
        lend Transaction(log="pg") except:
            pass

def saved[D: Database](db: D) -> str fails Nope:
    with db.transaction()? as tx:
        count = db.run("abc")?
        return f"{tx.log} {count}"
    return ""

def twice[D: Database](db: D) -> str fails Nope:
    first = saved(db)?
    return f"{first}/{saved(db)?}"

def plain(db: Database) -> int fails Nope:
    with db.transaction()? as tx:
        return len(tx.log)
    return 0

def main(stdout: Stdout) fails Nope:
    stdout.print(saved(Lite(name="a"))?, saved(Postgres(host="b"))?, saved(Lite(name="c"))?)
    stdout.print(twice(Postgres(host="d"))?, saved[Lite](Lite(name="e"))?)
    stdout.print(plain(Lite(name="f"))?, plain(Postgres(host="g"))?)
"#,
        "lite 3 pg 6 lite 3\npg 6/pg 6 lite 3\n4 2\n",
    )
}

/// A function whose last line is a `with` whose block always fails leaves on every way, once the
/// source is written in: with a cleanup that fails too, in each branch of an `if`, and with no
/// cleanup. So does one ending in a `match` whose `ref` case always fails. Before, the written-in body seemed to end giving back nothing, and the build stopped
/// with an internal error. The oracle prints the same, debug and release.
#[test]
fn a_function_ending_in_a_with_that_fails_builds_natively() -> std::io::Result<()> {
    if !ready() {
        return Ok(());
    }
    prints_in_both_builds("with_fails_last", WITH_FAILS_LAST, "unguard 3\n3\n2 [\"Refused(code=1)\"]\n0\n")?;
    prints_in_both_builds("with_fails_last_ways", WITH_FAILS_LAST_WAYS, "unguard 7\nunguard 2\n7 -2 8\n")?;
    // A function ending in a `match` whose `ref` case always fails, which ends failing too.
    prints_in_both_builds("ref_case_fails_last", REF_CASE_FAILS_LAST, "5 Kind.Slider(value=5)\n")
}

const REF_CASE_FAILS_LAST: &str = r"error Oops:
    code: int

enum Kind:
    Slider(value: int)
    Empty

def bump(ref kind: Kind) -> int fails Oops:
    match kind:
        case .Slider(ref value):
            value += 1
            fail Oops(code=value)
        case _:
            return 0

def main(stdout: Stdout):
    mut kind = Kind.Slider(value=4)
    got = bump(ref kind) except why:
        why.code
    stdout.print(got, kind)
";

const WITH_FAILS_LAST: &str = r#"error Refused:
    code: int

struct Tally:
    count: int

def guarded(code: int, stdout: Stdout) -> with Tally fails Refused:
    lend Tally(count=code) except:
        stdout.print("unguard", code)
        if code % 3 == 0:
            fail Refused(code=code + 1000)

def run(code: int, stdout: Stdout) -> int fails Refused:
    with guarded(code, stdout)? as tally:
        fail Refused(code=tally.count)

def inner() -> int fails Refused:
    fail Refused(code=1)

def outer() -> int fails Refused:
    value = inner() except why:
        fail Refused(code=why.code + 1)
    return value

def main(stdout: Stdout):
    got = run(3, stdout) except why:
        why.code
    stdout.print(got)
    again = outer() except why:
        stdout.print(why.code, why.notes())
        0
    stdout.print(again)
"#;

const WITH_FAILS_LAST_WAYS: &str = r#"error Refused:
    code: int

struct Tally:
    count: int

def guarded(code: int, stdout: Stdout) -> with Tally:
    lend Tally(count=code) except:
        stdout.print("unguard", code)
    stdout.print("closed", code)

def plain(code: int) -> with Tally:
    lend Tally(count=code)

def branches(code: int, stdout: Stdout) -> int fails Refused:
    with guarded(code, stdout) as tally:
        if tally.count > 5:
            fail Refused(code=tally.count)
        else:
            fail Refused(code=-tally.count)

def bare(code: int) -> str fails Refused:
    with plain(code) as tally:
        fail Refused(code=tally.count * 2)

def main(stdout: Stdout):
    first = branches(7, stdout) except why:
        why.code
    second = branches(2, stdout) except why:
        why.code
    third = bare(4) except why:
        f"{why.code}"
    stdout.print(first, second, third)
"#;

/// A function whose last line is a `with` whose block always returns gives back a value on every
/// way, once the source is written in: alone, in each branch of an `if`, and in each case of
/// a `match`.
#[test]
fn a_function_ending_in_a_with_that_returns_builds_natively() -> std::io::Result<()> {
    if !ready() {
        return Ok(());
    }
    prints_in_both_builds(
        "with_returns_last",
        r#"struct Session:
    log: str

struct Lite:
    name: str

    def session(self) -> with Session:
        lend Session(log="lite") except:
            pass

def direct(store: Lite, text: str) -> str:
    with store.session() as session:
        return f"{session.log} {text}"

def branched(store: Lite, long: bool) -> int:
    if long:
        with store.session() as session:
            return len(session.log) * 10
    else:
        with store.session() as session:
            return len(session.log)

def matched(store: Lite, n: int) -> int:
    match n:
        case 0:
            with store.session() as session:
                return len(session.log) * 100
        case _:
            with store.session() as session:
                return len(session.log) + n

def main(stdout: Stdout):
    store = Lite(name="a")
    stdout.print(direct(store, "x"), branched(store, long=True), branched(store, long=False))
    stdout.print(matched(store, 0), matched(store, 3))
"#,
        "lite x 40 4\n400 7\n",
    )
}

/// A function whose last line is a `with` over a source that can fail after its `lend`, whose
/// block's last line is the value it gives back: alone, in each branch of an `if`, and in a case
/// of a `match`. The source's code after `lend` is written in after the block, so the value was
/// lost and the build stopped with an internal error. A failure after `lend` still passes up.
#[test]
fn a_with_whose_last_line_is_the_functions_value_builds_natively() -> std::io::Result<()> {
    if !ready() {
        return Ok(());
    }
    prints_in_both_builds(
        "with_last_value",
        r#"error Refused:
    code: int

struct Tally:
    count: int

def held(code: int) -> with Tally fails Refused:
    lend Tally(count=code)
    if code == 3:
        fail Refused(code=code)

def counted(code: int) -> int fails Refused:
    with held(code)? as tally:
        return tally.count

def branched(code: int, twice: bool) -> int fails Refused:
    if twice:
        with held(code)? as tally:
            return tally.count * 2
    else:
        with held(code)? as tally:
            return tally.count

def matched(code: int) -> str fails Refused:
    match code:
        case 0:
            return "none"
        case _:
            with held(code)? as tally:
                return f"tally {tally.count}"

def main(stdout: Stdout):
    counted_value = counted(4) except Refused(): 0
    counted_value2 = counted(3) except Refused(): 0
    stdout.print(counted_value, counted_value2)
    branched_value = branched(4, twice=True) except Refused(): 0
    branched_value2 = branched(5, twice=False) except Refused(): 0
    branched_value3 = branched(3, twice=True) except Refused(): -1
    stdout.print(branched_value, branched_value2, branched_value3)
    matched_value = matched(0) except Refused(): "failed"
    matched_value2 = matched(6) except Refused(): "failed"
    matched_value3 = matched(3) except Refused(): "failed"
    stdout.print(matched_value, matched_value2, matched_value3)
"#,
        "4 0\n8 5 -1\nnone tally 6 failed\n",
    )
}

/// A source can fail and lend inside a `with` of its own, as one lending a channel's end it reads
/// once the caller's block ends. Lowering wrote the inner `with` in inside the source itself too,
/// where the loop a failing block runs in put the `lend` inside it, and the build stopped with an
/// internal error. Now the source's body is written in only where it's used: the source reads
/// what the block sent, its `except:` runs when the block fails, and a `break` in the caller's
/// loop still lets it finish.
#[test]
fn a_failing_source_lends_inside_a_with_of_its_own() -> std::io::Result<()> {
    if !ready() {
        return Ok(());
    }
    prints_in_both_builds(
        "failing_source_lends_inside_with",
        FAILING_SOURCE_LENDS_INSIDE_WITH,
        "source got 1\nblock done\nsource cleaned up after a failed block\nrun 3: stopped early\nsource got 7\nrun 7: stopped early\nsource got 1\nafter 1\nsource got 2\nloop done\n",
    )
}

const FAILING_SOURCE_LENDS_INSIDE_WITH: &str = r#"from std.concurrent import Sender, channel

error Stopped:
    Early

    def message(self) -> str:
        return "stopped early"

def feed(stdout: Stdout) -> with Sender[int] fails Stopped:
    with channel[int](4) as numbers:
        lend numbers.sender() except:
            stdout.print("source cleaned up after a failed block")
        got = numbers.receive()
        if got is not None:
            stdout.print(f"source got {got}")
        if got == 7:
            fail .Early

def run(stdout: Stdout, number: int) fails Stopped:
    with feed(stdout)? as sender:
        sender.send(number) except why:
            stdout.print(f"{why}")
        if number == 3:
            fail .Early
    stdout.print("block done")

def looped(stdout: Stdout) fails Stopped:
    for number in [1, 2, 3]:
        with feed(stdout)? as sender:
            sender.send(number) except why:
                stdout.print(f"{why}")
            if number == 2:
                break
        stdout.print(f"after {number}")
    stdout.print("loop done")

def main(stdout: Stdout) fails Stopped:
    for number in [1, 3, 7]:
        run(stdout, number) except why:
            stdout.print(f"run {number}: {why.message()}")
    looped(stdout)?
"#;

/// `with` sources, written in where they're used: a method one and a function one, one inside
/// the other, with `ref` parameters, the caller's block leaving by `return` from inside a loop,
/// by `break`, and by failing, which runs the `lend`'s `else:` and skips the cleanup below it.
/// A whole line that's a `?` on a method giving back nothing fails the block too, and an
/// `else:` written in at two places keeps each copy's `_ = ...` apart.
#[test]
fn with_sources_lend_to_their_callers_blocks_natively() -> std::io::Result<()> {
    if !ready() {
        return Ok(());
    }
    same_as_expected_in_both_builds("with_sources", WITH_SOURCES)
}

const WITH_SOURCES: &str = "error DbError:
    why: str

struct Log:
    lines = list[str]()

struct Db:
    name: str

    def session(self, user: str, ref log: Log) -> with str fails DbError:
        if user == \"\":
            fail DbError(why=\"who?\")
        log.lines.append(f\"open {self.name} for {user}\")
        lend f\"{self.name}:{user}\" except:
            log.lines.append(f\"failed {user}\")
        log.lines.append(f\"close {user}\")

def scoped(ref log: Log, label: str) -> with int:
    log.lines.append(f\"enter {label}\")
    lend len(label)
    log.lines.append(f\"leave {label}\")

def check(n: int) -> int fails DbError:
    if n == 3: fail DbError(why=\"three\")
    return n

struct Probe:
    held: int

    def poke(self) fails DbError:
        if self.held > 5: fail DbError(why=\"big\")

def probe(held: int, ref log: Log) -> with Probe fails DbError:
    lend Probe(held=held) except:
        _ = len(log.lines)
        log.lines.append(f\"probe {held} failed\")

def poked(held: int, ref log: Log) fails DbError:
    with probe(held, ref log)? as box:
        box.poke()?
        log.lines.append(f\"poked {held}\")
        box.poke()?

def first_big(db: Db, ref log: Log, limit: int) -> int fails DbError:
    with db.session(\"ana\", ref log)? as session:
        with scoped(ref log, session) as size:
            for n in range(10):
                if check(n)? + size > limit:
                    return n
    return -1

def count(db: Db, ref log: Log) -> int fails DbError:
    mut total = 0
    while True:
        with db.session(\"bo\", ref log)? as session:
            total += len(session)
            if total > 10:
                break
    return total

def main(stdout: Stdout):
    db = Db(name=\"main\")
    mut log = Log()
    first_big_value = first_big(db, ref log, limit=5) except DbError(): -9
    stdout.print(first_big_value)
    first_big_value2 = first_big(db, ref log, limit=50) except DbError(): -9
    stdout.print(first_big_value2)
    count_value = count(db, ref log) except DbError(): -9
    stdout.print(count_value)
    for held in [1, 9]:
        _ = poked(held, ref log) except error:
            stdout.print(error.why)
            continue
        stdout.print(\"poked\")
    for line in log.lines:
        stdout.print(line)
";

/// A name a source's `match` binds is its own, wherever the source is written in: a `lend` inside
/// a case, a name used after one, and a name that's bound in one place and assigned in another.
#[test]
fn a_with_source_can_lend_and_bind_names_in_its_match() -> std::io::Result<()> {
    if !ready() {
        return Ok(());
    }
    let printed = printed_by(
        "lending_in_a_match",
        "error Boom:
    at: int

def made() -> int fails Boom:
    return 5

def held_open(stdout: Stdout) -> with int fails Boom:
    conn = made() except problem:
        fail problem
    lend conn
    stdout.print(\"done\", conn)

def later(stdout: Stdout) -> with int fails Boom:
    conn = 3
    lend conn
    found = made() except problem:
        fail problem
    stdout.print(found + conn)

def bound_then_assigned(stdout: Stdout) -> with int fails Boom:
    lend 1
    got = made() except conn:
        fail conn
    stdout.print(\"conn\", got)
    conn = 2
    stdout.print(conn)

def main(stdout: Stdout) fails Boom:
    with held_open(stdout)? as held:
        stdout.print(held)
    with later(stdout)? as more:
        stdout.print(more)
    with bound_then_assigned(stdout)? as again:
        stdout.print(again)
",
    )?;
    assert_eq!(printed, "5\ndone 5\n3\n8\n1\nconn 5\n2\n");
    Ok(())
}

/// Several handles in one `with` open in order and finish innermost first, natively. One that
/// fails to open runs the `else:` of each opened before it, a block that fails runs every one's,
/// and a source that lends a tuple splits it into a name each.
#[test]
fn several_handles_in_one_with_finish_innermost_first_natively() -> std::io::Result<()> {
    if !ready() {
        return Ok(());
    }
    same_as_expected_in_both_builds("with_handles", WITH_HANDLES)
}

const WITH_HANDLES: &str = r#"error Refused:
    who: str

struct Log:
    lines = list[str]()

def opened(name: str, ref log: Log) -> with str fails Refused:
    if name == "bad":
        fail Refused(who=name)
    log.lines.append(f"open {name}")
    lend name except:
        log.lines.append(f"undo {name}")
    log.lines.append(f"close {name}")

def pair(ref log: Log) -> with (int, str):
    log.lines.append("split")
    lend (7, "w")
    log.lines.append("joined")

def both(first: str, second: str, ref log: Log) -> int fails Refused:
    with opened(first, ref log)? as left, opened(second, ref log)? as right:
        log.lines.append(f"use {left} {right}")
        if right == "c":
            fail Refused(who="late")
    return 1

def main(stdout: Stdout):
    mut log = Log()
    both_value = both("a", "b", ref log) except Refused(): -1
    stdout.print(both_value)
    stdout.print(log.lines)
    log.lines.clear()
    both_value2 = both("a", "bad", ref log) except Refused(): -1
    stdout.print(both_value2)
    stdout.print(log.lines)
    log.lines.clear()
    both_value3 = both("a", "c", ref log) except Refused(): -1
    stdout.print(both_value3)
    stdout.print(log.lines)
    log.lines.clear()
    with pair(ref log) as reader, writer:
        log.lines.append(f"{reader} {writer}")
    stdout.print(log.lines)
"#;

/// Several values in one `with` that names none, as `with launch(a)?, launch(b)?:`, open in order
/// and finish innermost first, natively, as when each is named. Before, they were taken as one
/// tuple, which checked but didn't build: "isn't lowered yet: it uses a value of type with ...".
#[test]
fn several_values_in_one_with_naming_none_build_natively() -> std::io::Result<()> {
    if !ready() || !crate::executables::threads_runtime_built() {
        return Ok(());
    }
    prints_in_both_builds(
        "with_naming_none",
        WITH_NAMING_NONE,
        "[\"open a\", \"open b\", \"use\", \"close b\", \"close a\"]\n3\n",
    )
}

const WITH_NAMING_NONE: &str = r#"from std.concurrent import Channel, Closed, Crashed, channel

struct Log:
    lines = list[str]()

def opened(name: str, ref log: Log) -> with str:
    log.lines.append(f"open {name}")
    lend name
    log.lines.append(f"close {name}")

def produce(out: Channel[int], value: int) fails Closed:
    out.send(value)?

def main(stdout: Stdout) fails Closed | Crashed:
    mut log = Log()
    with opened("a", ref log), opened("b", ref log):
        log.lines.append("use")
    stdout.print(log.lines)
    with channel[int](size=4) as numbers:
        with launch(() => produce(numbers, 1))?, launch(() => produce(numbers, 2))?:
            pass
        first = numbers.receive() else 0
        second = numbers.receive() else 0
        stdout.print(first + second)
"#;

/// A generator's failure passes up however the generator was reached: from a name, and from inside
/// `with` blocks, where the loop is over a name too, as well as from the loop that calls it.
#[test]
fn a_generators_failure_passes_up_from_a_name_or_a_with() -> std::io::Result<()> {
    if !ready() {
        return Ok(());
    }
    let source = "def checked(limit: int) -> Iterator[int] fails IoError:
    for at in range(limit):
        if at == 2: fail .Other(reason=\"stop\")
        yield at

def source() -> with int:
    lend 1 except:
        pass

def in_a_name(limit: int) -> int fails IoError:
    mut seen = 0
    made = checked(limit)?
    for at in made:
        seen += at
    return seen

def in_with(limit: int) -> int fails IoError:
    mut seen = 0
    with source() as held:
        for at in checked(limit)?:
            seen += at + held
    return seen

def nested(limit: int) -> int fails IoError:
    mut seen = 0
    with source() as outer:
        with source() as inner:
            for at in checked(limit)?:
                seen += at + outer + inner
    return seen

def listed(limit: int) -> list[int] fails IoError:
    return [at * 2 for at in checked(limit)?]

## What `run` gave, or what it failed with.
def said[T](run: () -> T fails IoError) -> str:
    value = run() except why:
        return f\"{why}\"
    return f\"{value}\"

def main(stdout: Stdout):
    stdout.print(said(() => in_a_name(5)?), said(() => in_a_name(2)?))
    stdout.print(said(() => in_with(5)?), said(() => in_with(2)?))
    stdout.print(said(() => nested(5)?), said(() => nested(2)?))
    stdout.print(said(() => listed(5)?), said(() => listed(2)?))
";
    // Printed, an `IoError` gives its words: what it holds as its reason.
    let stop = "stop";
    let wanted = format!("{stop} 1\n{stop} 3\n{stop} 5\n{stop} [0, 2]\n");
    let dir = folder("generator_failure")?;
    let program = dir.join("failing.fen");
    std::fs::write(&program, source)?;
    let (program, output) = (program.to_string_lossy().into_owned(), dir.join("failing"));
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
        assert_eq!(
            String::from_utf8_lossy(&ran.stdout),
            wanted,
            "{how:?}: {}",
            String::from_utf8_lossy(&ran.stderr)
        );
    }
    std::fs::remove_dir_all(&dir)?;
    Ok(())
}

/// A generator abandoned while a `with` source's block is open runs the source's cleanup then, as
/// a `break` out of the block would, and one run to its end runs it as it goes past.
#[test]
fn an_abandoned_generator_runs_its_open_sources_cleanup() -> std::io::Result<()> {
    if !ready() {
        return Ok(());
    }
    let printed = printed_by(
        "abandoned_source",
        "struct Door:
    name: str

def opened(name: str, stdout: Stdout) -> with Door:
    door = Door(name=name)
    lend door except:
        stdout.print(\"failed\", name)
    stdout.print(\"closed\", name)

def held(name: str, stdout: Stdout) -> Iterator[int]:
    with opened(name, stdout) as door:
        yield 1
        yield 2

def main(stdout: Stdout):
    for n in held(\"left early\", stdout):
        stdout.print(\"got\", n)
        break
    stdout.print(\"after the loop\")
    stdout.print(sum(n for n in held(\"run out\", stdout)))
",
    )?;
    assert_eq!(printed, "got 1\nclosed left early\nafter the loop\nclosed run out\n3\n");
    Ok(())
}

/// Each source a generator holds open where it's let go closes then, innermost first and once:
/// not its `else:`, which is for a block that fails, and nothing for a block that already ended
/// or a generator that never started. A `return` out of the loop lets go of it too.
#[test]
fn an_abandoned_generator_closes_each_open_source_once_innermost_first() -> std::io::Result<()> {
    if !ready() {
        return Ok(());
    }
    let printed = printed_by("abandoned_sources", ABANDONED_SOURCES)?;
    assert_eq!(
        printed,
        "got 0\nclosed inner 0\ngot 1\nclosed inner 1\nclosed outer\n--\ngot 1\nclosed short\ngot 2\n--\n\
         closed inner 0\nclosed inner 1\nclosed outer\nkept 1\n--\nnever started\n"
    );
    Ok(())
}

const ABANDONED_SOURCES: &str = r#"struct Door:
    name: str

def opened(name: str, stdout: Stdout) -> with Door:
    door = Door(name=name)
    lend door except:
        stdout.print("failed", name)
    stdout.print("closed", name)

def nested(stdout: Stdout) -> Iterator[int]:
    with opened("outer", stdout) as outer:
        for n in range(3):
            with opened(f"inner {n}", stdout) as inner:
                yield n
    yield 99

def after_the_block(stdout: Stdout) -> Iterator[int]:
    with opened("short", stdout) as door:
        yield 1
    yield 2

def kept(stdout: Stdout) -> int:
    walk = nested(stdout)
    for n in walk:
        if n == 1:
            return n
    return 0

def main(stdout: Stdout):
    for n in nested(stdout):
        stdout.print("got", n)
        if n == 1:
            break
    stdout.print("--")
    for n in after_the_block(stdout):
        stdout.print("got", n)
        if n == 2:
            break
    stdout.print("--")
    stdout.print("kept", kept(stdout))
    stdout.print("--")
    never = nested(stdout)
    stdout.print("never started")
"#;

/// A failure already leaving through a loop whose generator's cleanup fails too is the one that
/// leaves, carrying the cleanup's as a note, as a `with` block's failing `else:` does.
#[test]
fn a_cleanup_failing_as_a_failure_leaves_a_loop_is_a_note_on_it() -> std::io::Result<()> {
    if !ready() {
        return Ok(());
    }
    let printed = printed_by("cleanup_failing_noted", CLEANUP_FAILING_NOTED)?;
    assert_eq!(
        printed,
        "closing broke\nbroke failed Shut(name=\"broke\")\nclosing returned\nreturned failed Shut(name=\"returned\")\n\
         closing failing\nfailing failed Other(why=\"in the loop\") [\"Shut(name=\\\"failing\\\")\"]\n"
    );
    Ok(())
}

const CLEANUP_FAILING_NOTED: &str = r#"error Shut:
    name: str

error Other:
    why: str

struct Door:
    name: str

def opened(name: str, stdout: Stdout) -> with Door fails Shut:
    door = Door(name=name)
    lend door
    stdout.print("closing", name)
    fail Shut(name=name)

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
        fail Other(why="in the loop")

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

/// A generic `with` source and a generic function's copy hold the types they're given
/// themselves, never their text: a program's own `Delivery`, which the checker holds under a
/// name a program can't write, a field named by a keyword, and nested generics come through
/// unchanged.
#[test]
fn a_generic_source_and_copy_carry_any_type_the_checker_holds_through_unchanged() -> std::io::Result<()> {
    if !ready() {
        return Ok(());
    }
    assert_eq!(
        printed_by(
            "held_any_type",
            r#"# The library has a `Delivery` too: this one is the program's own.
struct Delivery:
    parcel: str
    if: int

def held[T](value: T) -> with T:
    lend value

def first[T](items: list[T]) -> T:
    return items[0]

def main(stdout: Stdout):
    with held(Delivery(parcel="box", if=3)) as delivery:
        stdout.print(delivery.parcel, delivery.if)
    nested: dict[str, list[(int, Delivery)]] = {"a": [(1, Delivery(parcel="x", if=1))]}
    with held(nested) as kept:
        stdout.print(len(kept["a"]), kept["a"][0][1].if)
    stdout.print(first([Delivery(parcel="y", if=2)]).parcel)
    stdout.print(first([[(1, Delivery(parcel="z", if=4))]])[0][1].parcel)
"#
        )?,
        "box 3\n1 1\ny\nz\n"
    );
    Ok(())
}

/// A program built against one runtime library isn't handed back from the store for another of the
/// same name and stamp built another way from the same source (#2593): the threads runtime, put
/// where the plain one goes, gives another program, and the plain one put back gives the first
/// back from the store.
#[test]
fn a_runtime_built_another_way_from_the_same_source_builds_another_program() -> std::io::Result<()> {
    if !ready() || !runtime_built() || !crate::executables::runtime_beside_fennec() {
        return Ok(());
    }
    let fennec = Path::new(env!("CARGO_BIN_EXE_fennec"));
    let plain = fennec.with_file_name(crate::executables::runtime_file());
    let threaded = fennec.with_file_name("libfennec_runtime_threads.a");
    if !threaded.is_file() {
        return Ok(());
    }
    let dir = folder("runtime-contents")?;
    let mine = dir.join("bin");
    std::fs::create_dir_all(&mine)?;
    let fennec_here = mine.join(fennec.file_name().unwrap_or_default());
    if std::fs::hard_link(fennec, &fennec_here).is_err() {
        std::fs::copy(fennec, &fennec_here)?;
    }
    let program = dir.join("hello.fen");
    std::fs::write(&program, "def main(stdout: Stdout):\n    stdout.print(\"hello\")\n")?;
    let library = mine.join(crate::executables::runtime_file());
    let built_with = |runtime: &Path, name: &str| -> std::io::Result<Vec<u8>> {
        // A copy, so the library is a new file each time, as one built again is.
        std::fs::copy(runtime, &library)?;
        let output = dir.join(name);
        let built = Command::new(&fennec_here)
            .args(["build", &program.to_string_lossy(), "-o", &output.to_string_lossy()])
            .env("FENNEC_HOME", &dir)
            .env_remove("FENNEC_THREADS_RUNTIME")
            .output_before(FENNEC_DEADLINE)?;
        assert!(built.status.success(), "{}", String::from_utf8_lossy(&built.stderr));
        std::fs::read(output)
    };
    let first = built_with(&plain, "first")?;
    let other = built_with(&threaded, "other")?;
    let again = built_with(&plain, "again")?;
    std::fs::remove_dir_all(&dir)?;
    assert!(first != other, "the program built against the plain runtime was handed back for another");
    assert!(first == again, "the plain runtime put back didn't give back the first program");
    Ok(())
}

/// A union's method runs the one of the type its value holds, natively: on the union, in each
/// `match` case and in a loop over a list of them. A `with` source does too once it's narrowed
/// with `is`, where each branch's `store` is its own type.
#[test]
fn a_unions_methods_and_narrowed_sources_run_the_member_it_holds() -> std::io::Result<()> {
    if !ready() {
        return Ok(());
    }
    prints_in_both_builds(
        "union_members_run",
        r#"error Nope:
    why: str

struct Transaction:
    log: str

struct Lite:
    name: str

    def run(self, text: str) -> int fails Nope:
        return len(text)

    def transaction(self) -> with Transaction fails Nope:
        lend Transaction(log="lite") except:
            pass

struct Postgres:
    host: str

    def run(self, text: str) -> int fails Nope:
        return len(text) * 2

    def transaction(self) -> with Transaction fails Nope:
        lend Transaction(log="pg") except:
            pass

type Store = Lite | Postgres

struct Mem:
    size: int

    def run(self, text: str) -> int fails Nope:
        return len(text) * 3

type Three = Lite | Postgres | Mem

def saved(store: Store) -> str fails Nope:
    if store is Lite:
        with store.transaction()? as tx:
            count = store.run("abc")?
            return f"{tx.log} {count}"
    else:
        with store.transaction()? as tx:
            count = store.run("abcd")?
            return f"{tx.log} {count}"
    return ""

def ran(store: Three) -> int fails Nope:
    match store:
        case Lite(name=_):
            return store.run("a")?
        case Postgres(host=_):
            return store.run("a")?
        case Mem(size=_):
            return store.run("a")?

def main(stdout: Stdout) fails Nope:
    stdout.print(saved(Lite(name="a"))?, saved(Postgres(host="b"))?)
    stdout.print(ran(Lite(name="a"))?, ran(Postgres(host="b"))?, ran(Mem(size=1))?)
    stores: list[Three] = [Lite(name="a"), Postgres(host="b"), Mem(size=1)]
    for store in stores:
        stdout.print(store.run("ab")?)
"#,
        "lite 3 pg 8\n1 2 3\n2\n4\n6\n",
    )
}

/// A union's method called on what's neither a name nor a field, as `shapes[1].area()` or
/// `pick(True).area()`, works it out once and runs the method of the member it holds. Native
/// code refused it, as each member's branch read it again.
#[test]
fn a_unions_method_runs_on_a_union_read_from_a_list_or_a_call() -> std::io::Result<()> {
    if !ready() {
        return Ok(());
    }
    prints_in_both_builds(
        "union_method_read_once",
        r"struct Circle:
    radius: float

    def area(self) -> float:
        return 3.0 * self.radius * self.radius

struct Square:
    side: float

    def area(self) -> float:
        return self.side * self.side

type Shape = Circle | Square

def pick(round: bool) -> Shape:
    if round:
        return Circle(radius=1.0)
    return Square(side=2.0)

def main(stdout: Stdout):
    shapes: list[Shape] = [Circle(radius=1.0), Square(side=2.0)]
    stdout.print(shapes[1].area(), shapes[0].area(), pick(True).area(), pick(False).area())
    mut total = 0.0
    for at in range(2):
        total += shapes[at].area()
    stdout.print(total)
",
        "4.0 3.0 3.0 4.0\n7.0\n",
    )
}

/// A `with` source called on a name holding a union runs the source of the member it holds,
/// natively: on two members and on three, twice in one function, and on a name given a union
/// from a field.
#[test]
fn a_with_source_on_a_union_runs_the_member_it_holds_natively() -> std::io::Result<()> {
    if !ready() {
        return Ok(());
    }
    prints_in_both_builds(
        "union_sources",
        r#"error Nope:
    why: str

struct Transaction:
    log: str

struct Lite:
    name: str

    def run(self, text: str) -> int fails Nope:
        return len(text)

    def transaction(self) -> with Transaction fails Nope:
        lend Transaction(log="lite") except:
            pass

struct Mem:
    size: int

    def run(self, text: str) -> int fails Nope:
        return len(text) * 3

    def transaction(self) -> with Transaction fails Nope:
        lend Transaction(log=f"mem{self.size}") except:
            pass

struct Postgres:
    host: str

    def run(self, text: str) -> int fails Nope:
        return len(text) * 2

    def transaction(self) -> with Transaction fails Nope:
        lend Transaction(log="pg") except:
            pass

type Store = Lite | Postgres

type Three = Lite | Postgres | Mem

struct Holder:
    db: Three

def saved(store: Store) -> str fails Nope:
    with store.transaction()? as tx:
        count = store.run("abc")?
        return f"{tx.log} {count}"
    return ""

def three(store: Three) -> str fails Nope:
    mut seen = ""
    with store.transaction()? as tx:
        seen = tx.log
    with store.transaction()? as tx:
        seen = f"{seen}+{tx.log}"
    return seen

def held(holder: Holder) -> int fails Nope:
    db = holder.db
    with db.transaction()? as tx:
        return len(tx.log)
    return 0

def main(stdout: Stdout) fails Nope:
    stdout.print(saved(Lite(name="a"))?, saved(Postgres(host="b"))?)
    stdout.print(three(Lite(name="a"))?, three(Postgres(host="b"))?, three(Mem(size=7))?)
    stdout.print(held(Holder(db=Mem(size=42)))?, held(Holder(db=Lite(name="x")))?)
"#,
        "lite 3 pg 6\nlite+lite pg+pg mem7+mem7\n5 4\n",
    )
}

/// A `with` block changes what its source lends whatever the source calls it, by a method and
/// through a `ref` parameter, and the source reads after its `lend` what the block left. A name
/// the source gave it stopped the compiler before: it was lent as one that can't change.
#[test]
fn a_block_changes_what_its_source_lends_whatever_the_source_calls_it() -> std::io::Result<()> {
    if !ready() {
        return Ok(());
    }
    prints_holding_nothing(
        "what_is_lent_changes",
        include_str!("../fixtures/what_is_lent_changes.fen"),
        include_str!("../fixtures/what_is_lent_changes.out"),
    )
}

/// A `with` source given a field or an item to change, `ref game.world.spots[at].name`, or a method
/// of one that changes it, changes it where it is, its indexes worked out once. Only one given a
/// whole name built.
#[test]
fn a_source_changes_the_field_or_item_its_given() -> std::io::Result<()> {
    if !ready() {
        return Ok(());
    }
    prints_holding_nothing(
        "sources_given_places",
        include_str!("../fixtures/sources_given_places.fen"),
        include_str!("../fixtures/sources_given_places.out"),
    )
}

/// A source given what a `lock` holds changes it in its cleanup too, which a failure then puts back
/// with the rest of the block: the cleanup, a function for a crash to run, was refused.
#[test]
fn a_sources_cleanup_changes_what_a_lock_holds() -> std::io::Result<()> {
    if !ready() {
        return Ok(());
    }
    prints_holding_nothing(
        "cleanup_in_a_lock",
        "\
error Oops:
    Empty

def source(ref here: int, given: int) -> with int:
    here += given
    lend here except:
        here = 17
    here += 1

def failing(cell: shared int, given: int) -> int fails Oops:
    lock cell as ref inside:
        with source(ref inside, given) as lent:
            if lent > 5: fail .Empty
        return inside

def main(stdout: Stdout):
    shared cell = 1
    first = failing(cell, 2) except .Empty: -1
    stdout.print(first)
    second = failing(cell, 5) except .Empty: -1
    stdout.print(second)
    lock cell as now:
        stdout.print(now)
",
        "4\n-1\n4\n",
    )
}

/// `list[int?]()` in a source's cleanup names a type, and its `?` passes no failure up: it was
/// taken for one, and the program didn't build.
#[test]
fn an_optional_type_in_a_cleanup_isnt_a_failure_passed_up() -> std::io::Result<()> {
    if !ready() {
        return Ok(());
    }
    prints_holding_nothing(
        "optional_type_in_a_cleanup",
        r#"error Oops:
    Empty

def source(given: int, stdout: Stdout) -> with int:
    mut rows: list[int?] = []
    lend given except:
        rows.extend(list[int?]())
        stdout.print("undone", rows)

def half(n: int) -> int fails Oops:
    if n == 0: fail .Empty
    return n // 2

def use(n: int, stdout: Stdout) -> int fails Oops:
    with source(n, stdout) as lent:
        return half(lent)?

def main(stdout: Stdout):
    got = use(4, stdout) except .Empty: -1
    also = use(0, stdout) except .Empty: -1
    stdout.print(got, also)
"#,
        "undone []\n2 -1\n",
    )
}

/// A program that saves something as JSON or sorts what has its own `<` is checked once more on its
/// way to being built, to see which of std's code to call: held to the rules for what's written,
/// what a cleanup in a lock is written in as was refused, and saving a `list[str]` with it.
#[test]
fn a_program_with_a_cleanup_in_a_lock_saves_and_sorts() -> std::io::Result<()> {
    if !ready() {
        return Ok(());
    }
    prints_holding_nothing(
        "cleanup_in_a_lock_saving",
        r#"from std import json

struct Score:
    points: int

    def <(self, other: Score) -> bool:
        return self.points > other.points

def source(ref here: list[str]) -> with int:
    lend len(here) except:
        here = []
    here.append("closed")

def main(stdout: Stdout):
    shared cell = ["a"]
    lock cell as ref inside:
        with source(ref inside) as lent:
            stdout.print(lent)
        stdout.print(json.dumps(inside))
    stdout.print(sorted([Score(1), Score(3), Score(2)]))
"#,
        "1\n[\"a\", \"closed\"]\n[Score(points=3), Score(points=2), Score(points=1)]\n",
    )
}

/// A source's parameters, and what it lends, hold anything their types say, whatever a call is known
/// to give them: with the source written in where it's called, `kept = size` took on the `int` this
/// call gives and couldn't be given None after. It's so for a copy, a `ref`, a field given as one,
/// what an arrow or a generic function gives, what the block's own copy is given, and the rest of the
/// source once the block has run. And `assert shape is Round` builds beside a source.
#[test]
fn a_source_holds_anything_its_types_say_whatever_its_call_gives() -> std::io::Result<()> {
    if !ready() {
        return Ok(());
    }
    prints_holding_nothing(
        "with_values_known",
        r#"struct Round:
    names = ["a name long enough to be on the heap, surely"]

struct Square:
    more = 9

struct Pen:
    shape: Round | Square = Round()

def same[T](x: T) -> T: return x

def sizes(size: int?, stdout: Stdout) -> with int?:
    mut kept = size
    mut all = [size]
    get = () => size
    mut got = same(get())
    stdout.print(kept, all, got)
    kept = None
    got = None
    all.append(kept)
    stdout.print(kept, all, got)
    lend size

def shapes(ref shape: Round | Square, stdout: Stdout) -> with Round | Square:
    mut before = shape
    before = Square()
    lend shape
    mut after = shape
    stdout.print(before, after)
    after = Round()
    stdout.print(after, shape)

def generic[T](ref item: T) -> with T:
    lend item

def main(stdout: Stdout):
    mut size: int? = 4
    with generic(ref size) as ref held: held += 1
    stdout.print(size)
    with sizes(5, stdout) as held:
        mut own = held
        own = None
        stdout.print(held, own)
    mut mine: Round | Square = Round()
    assert mine is Round
    with shapes(ref mine, stdout) as ref held:
        assert held is Round
        held = Square()
    mut pen = Pen()
    if pen.shape is Round:
        with shapes(ref pen.shape, stdout) as ref held:
            mut own = held
            own = Square()
            stdout.print(own)
            held = Square()
    stdout.print(mine, pen)
"#,
        "5\n5 [5] 5\nNone [5, None] None\n5 None\n\
         Square(more=9) Square(more=9)\n\
         Round(names=[\"a name long enough to be on the heap, surely\"]) Square(more=9)\n\
         Square(more=9)\nSquare(more=9) Square(more=9)\n\
         Round(names=[\"a name long enough to be on the heap, surely\"]) Square(more=9)\n\
         Square(more=9) Pen(shape=Square(more=9))\n",
    )
}

/// What a source lends is the source's own, though it holds less where it's lent than its type says:
/// after `if maybe is None: maybe = Round()` it was a copy, and what the block gave it was lost.
#[test]
fn a_source_that_fills_in_what_it_lends_keeps_what_the_block_gives_it() -> std::io::Result<()> {
    if !ready() {
        return Ok(());
    }
    prints_holding_nothing(
        "with_filled_in",
        r#"struct Round:
    names = ["a name long enough to be on the heap, surely"]

def filled(ref maybe: Round?) -> with Round?:
    if maybe is None: maybe = Round()
    lend maybe

def made(stdout: Stdout) -> with Round?:
    mut own: Round? = Round()
    lend own
    stdout.print(own)

def narrow(ref size: int) -> with int?:
    lend size

def main(stdout: Stdout):
    mut maybe: Round? = None
    with filled(ref maybe) as ref held:
        if held is not None: held.names.append("b")
    stdout.print(maybe)
    with filled(ref maybe) as ref held: held = None
    stdout.print(maybe)
    with made(stdout) as ref held: held = None
    mut size = 4
    with narrow(ref size) as ref held:
        held = None
        stdout.print(held)
    stdout.print(size)
"#,
        "Round(names=[\"a name long enough to be on the heap, surely\", \"b\"])\nNone\nNone\nNone\n4\n",
    )
}

/// A name given in a `with` block ends with it, so the next block, a source around it or the rest of
/// the function can use it again as something else. A source with no cleanup for a failure is
/// written in with nothing round the block, so the second `text = ...` was read as changing the
/// first, and didn't build.
#[test]
fn a_name_given_in_a_with_block_ends_with_it() -> std::io::Result<()> {
    if !ready() {
        return Ok(());
    }
    prints_holding_nothing(
        "with_names_again",
        r#"def lent(size: int) -> with int:
    lend size

def around(stdout: Stdout) -> with str:
    with lent(1) as inner:
        text = inner
        stdout.print("up", text)
    with lent(2) as inner:
        text = f"a text long enough to be on the heap {inner}"
        lend text
    text = "down"
    stdout.print(text)

def main(stdout: Stdout):
    with lent(5) as held:
        text = held
        def twice(text: int) -> int: return text * 2
        stdout.print(text, twice(text))
    with lent(6) as held:
        mut text = "b"
        text += "c"
        def twice(text: str) -> str: return text + text
        stdout.print(text, twice(text), held)
    with around(stdout) as held:
        shared text = [1]
        lock ref text: text.append(2)
        first, second = len(held), 4
        stdout.print(held, text, first, second)
    with around(stdout) as held:
        first, second = "a", held
        stdout.print(first, second)
    mut text = 5.5
    text += 1.0
    first, second = 1, 2
    stdout.print(text, first, second)
"#,
        "5 10\nbc bcbc 6\nup 1\na text long enough to be on the heap 2 [1, 2] 38 4\ndown\nup 1\n\
         a a text long enough to be on the heap 2\ndown\n6.5 1 2\n",
    )
}
