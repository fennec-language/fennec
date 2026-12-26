//! Loops, generators and `enumerate`: what a loop makes, owns and leaves.

use std::fmt::Write as _;
use std::process::{Command, Output};

use crate::executables::{FENNEC_DEADLINE, Within};

use super::common::{
    both_built, counts_of, fennec, folder, printed_by, prints_built_checking_proofs_too,
    prints_holding_nothing, prints_in_both_builds, prints_with_nothing_left, read_until_its_last_use, ready,
    same_as_expected, same_as_expected_in_both_builds, same_as_pinned,
};

/// Lists and `Table`s a loop changes are made alone once, on the way into the loop, when nothing in
/// it can give them another owner, and not checked again inside it. Shared before the loop, copied
/// in it, given to a closure in it, written anew in it, changed by `Id`, and held by a task in it:
/// each prints what the reference evaluator prints, with nothing left, built either way and built
/// checking proofs, which checks each value is still alone where the check was left out.
#[test]
fn a_value_a_loop_gives_no_owner_is_made_alone_once_on_the_way_in() -> std::io::Result<()> {
    if !ready() || !crate::executables::threads_runtime_built() {
        return Ok(());
    }
    let source = include_str!("../fixtures/alone_in_loops.fen");
    let wanted = include_str!("../fixtures/alone_in_loops.out");
    prints_in_both_builds("alone_in_loops", source, wanted)?;
    assert!(counts_of("alone_in_loops_counts", source)?.ends_with(" live 0"));
    let dir = folder("alone_in_loops_proofs")?;
    let (program, executable) = (dir.join("alone.fen"), dir.join("alone"));
    std::fs::write(&program, source)?;
    let built = crate::executables::fennec_command()
        .args(["build"])
        .arg(&program)
        .arg("-o")
        .arg(&executable)
        .env("FENNEC_HOME", &dir)
        .env("FENNEC_CHECK_PROOFS", "1")
        .output_before(FENNEC_DEADLINE)?;
    assert!(built.status.success(), "{}", String::from_utf8_lossy(&built.stderr));
    let ran = Command::new(&executable).output_within()?;
    std::fs::remove_dir_all(&dir)?;
    assert_eq!(String::from_utf8_lossy(&ran.stdout), wanted, "{}", String::from_utf8_lossy(&ran.stderr));
    Ok(())
}

/// The count `for at, ref item in enumerate(items)` gives is the loop's own, though a `mut` name
/// outside it has that name, which keeps its value. Before, each pass wrote the count into it.
#[test]
fn an_enumerate_s_count_is_the_loop_s_own() -> std::io::Result<()> {
    if !ready() {
        return Ok(());
    }
    prints_in_both_builds("enumerate_count_own", ENUMERATE_COUNT_OWN, "101 [10, 21, 32]\n")
}

const ENUMERATE_COUNT_OWN: &str = r"def main(stdout: Stdout):
    mut at = 100
    mut items = [10, 20, 30]
    for at, ref item in enumerate(items):
        item += at
    at += 1
    stdout.print(at, items)
";

/// A loop over a tuple whose items join goes through them in order, each as the type the
/// checker joined: `int` for `(1, 2, 3)`, `int?` for `(1, None, 3)`, and a pair unpacked for
/// a tuple of pairs, in a comprehension too. Native code refused a loop over a tuple.
#[test]
fn a_loop_over_a_tuple_goes_through_its_items() -> std::io::Result<()> {
    if !ready() {
        return Ok(());
    }
    prints_in_both_builds(
        "tuple_loops",
        r#"def main(stdout: Stdout):
    mut total = 0
    for item in (1, 2, 3):
        total += item
    stdout.print(total)
    for maybe in (1, None, 3):
        stdout.print(maybe)
    for left, right in ((1, "a"), (2, "b")):
        stdout.print(left, right)
    stdout.print([word.upper() for word in ("x", "y")])
    for item in (4, 5, 6):
        if item == 5:
            continue
        stdout.print(item)
"#,
        "6\n1\nNone\n3\n1 a\n2 b\n[\"X\", \"Y\"]\n4\n6\n",
    )
}

/// A generator's item and what it keeps across a `yield` are its own: a struct holding a text in a
/// block of its own, yielded, and another kept from one item to the next, both read whole after.
#[test]
fn a_generator_owns_the_struct_it_yields_and_the_one_it_keeps() -> std::io::Result<()> {
    if !ready() {
        return Ok(());
    }
    let dir = folder("generator_owns_structs")?;
    let program = dir.join("generator_owns_structs.fen");
    std::fs::write(
        &program,
        r#"struct Note:
    at: int
    text: str

def long_text(n: int) -> str:
    return f"a note long enough to need a block of its own, number {n}"

def notes(count: int) -> Iterator[Note]:
    mut kept = Note(at=-1, text=long_text(-1))
    for at in range(count):
        yield Note(at=at, text=long_text(at))
        yield kept
        kept = Note(at=at, text=long_text(at * 10))
    return

def main(stdout: Stdout):
    mut whole = 0
    mut seen = 0
    for note in notes(6):
        seen += 1
        if note.text == long_text(note.at) or note.text == long_text(note.at * 10):
            whole += 1
    stdout.print(seen, whole)
    return
"#,
    )?;
    prints_with_nothing_left(&dir, &program, "12 12\n", &["1"])
}

/// `for field in fields(T):` is written out for each of `T`'s fields in each copy, with
/// `field.name` its name and `field.get(x)` its value, so a generic function can walk a struct and
/// what's inside it. A type with no fields gives none.
#[test]
fn a_generic_function_loops_over_a_types_fields_natively() -> std::io::Result<()> {
    if !ready() {
        return Ok(());
    }
    let printed = printed_by(
        "fields_of",
        "struct Inner:
    depth: int

struct Outer:
    name: str
    inner: Inner

def names[T](value: T, ref found: list[str]):
    for field in fields(T):
        found.append(field.name)
        names(field.get(value), ref found)

def say[V](name: str, value: V, stdout: Stdout):
    stdout.print(name, value)

def describe[T](value: T, stdout: Stdout):
    for field in fields(T):
        say(field.name, value=field.get(value), stdout=stdout)

def main(stdout: Stdout):
    mut found = list[str]()
    names(Outer(name=\"a\", inner=Inner(depth=1)), ref found)
    stdout.print(found)
    describe(Inner(depth=4), stdout)
",
    )?;
    assert_eq!(printed, "[\"name\", \"inner\", \"depth\"]\ndepth 4\n");
    Ok(())
}

/// A copy of a generic struct, like `Pair[int]`, has the generic's fields, of the types its
/// arguments give them. Its copy's name isn't a struct the checker knows, so the loop once found
/// no fields and printed `[]`.
#[test]
fn a_loop_over_a_generic_structs_fields_finds_them() -> std::io::Result<()> {
    if !ready() {
        return Ok(());
    }
    let printed = printed_by(
        "fields_of_generic",
        "struct Pair[T]:
    left: T
    right: T

struct Named[T]:
    name: str
    held: Pair[T]

def names[T](value: T, ref found: list[str]):
    for field in fields(T):
        found.append(field.name)
        names(field.get(value), ref found)

def say[V](name: str, value: V, stdout: Stdout):
    stdout.print(name, value)

def describe[T](value: T, stdout: Stdout):
    for field in fields(T):
        say(field.name, value=field.get(value), stdout=stdout)

def main(stdout: Stdout):
    mut found = list[str]()
    names(Named(name=\"a\", held=Pair(left=1.5, right=2.5)), ref found)
    stdout.print(found)
    describe(Pair(left=\"x\", right=\"y\"), stdout)
",
    )?;
    assert_eq!(printed, "[\"name\", \"held\", \"left\", \"right\"]\nleft x\nright y\n");
    Ok(())
}

/// A generator that fails: what asks for its next item gets the failure, by whichever error.
/// What a generator yields is kept across its stops even when nothing else reads it: a name a
/// generator expression captures, yielded as it is, and a parameter a generator yields. Natively
/// they came out empty once, as the stops saved only what the rest of the body read.
#[test]
fn a_generator_yielding_a_name_it_was_given_keeps_it() -> std::io::Result<()> {
    if !ready() {
        return Ok(());
    }
    same_as_expected_in_both_builds(
        "yields_a_name",
        r#"def joined(parts: Iterator[str]) -> str:
    mut whole = ""
    for part in parts:
        whole = whole + part
    return whole

def repeat(word: str, times: int) -> Iterator[str]:
    for _ in range(times):
        yield word

def main(stdout: Stdout):
    small = "ab"
    big = "a string long enough to live in a block"
    n = 7
    stdout.print(joined(small for _ in range(3)), len(joined(big for _ in range(2))))
    stdout.print(joined(repeat("kit", times=2)), sum(n for _ in range(4)), list(n for _ in range(2)))
"#,
    )
}

/// An optional a check has narrowed, used as what it holds: an optional union narrowed twice, to
/// holding something and then to one member, and `+=` on an optional, a loop's `ref` item, a local,
/// one that stays `None`. Each checked and didn't build (#2833). And an optional text set anew as a
/// list's item, by a `for ref` and by its place, and kept in a generator across a `yield`: each was
/// owned once too many where it's held, and never let go of. It prints what the reference evaluator
/// prints, in a dev build, a release one and one checking proofs, with nothing left.
#[test]
fn a_narrowed_optional_is_used_as_what_it_holds_and_set_anew_with_one_owner() -> std::io::Result<()> {
    if !ready() {
        return Ok(());
    }
    let (name, source) =
        ("narrowed_and_added_to", include_str!("../fixtures/changed_after/narrowed_and_added_to.fen"));
    prints_built_checking_proofs_too(
        name,
        source,
        include_str!("../fixtures/changed_after/narrowed_and_added_to.out"),
    )?;
    assert!(counts_of(name, source)?.ends_with(" live 0"), "{name}");
    Ok(())
}

/// A generator copied into the loop over it holds each argument as its parameter's type: a `str`
/// given for a `str?` is an optional in the copy. The copy once held it as the argument's type,
/// so `main` didn't build natively, as it read `str` as `str?`.
#[test]
fn a_copied_generator_holds_its_arguments_as_its_parameters_types() -> std::io::Result<()> {
    if !ready() {
        return Ok(());
    }
    same_as_expected_in_both_builds(
        "copied_parameter_types",
        r#"def or_else(word: str?) -> Iterator[str]:
    yield word else "nothing"

def when_given(word: str?) -> Iterator[str]:
    if word is not None:
        yield f"{word}!"

def main(stdout: Stdout):
    for word in or_else("hi"):
        stdout.print(word)
    for word in or_else(None):
        stdout.print(word)
    maybe: str? = "kept"
    for word in when_given(maybe):
        stdout.print(word)
    held = or_else("later")
    stdout.print(list(held), list(when_given("x")))
"#,
    )
}

/// A generator copied into what's made of it holds what it yields as its item: a `1` or a `None`
/// yielded where it yields `int?` is an `int?` in the copy. The copy once held them as their own
/// types, so a comprehension over it didn't build natively, as it read `int` as `int?`, and a
/// `list` of it wrote LLVM text `opt` refused.
#[test]
fn a_copied_generator_holds_what_it_yields_as_its_item() -> std::io::Result<()> {
    if !ready() {
        return Ok(());
    }
    same_as_expected_in_both_builds(
        "copied_yield_types",
        r#"def numbers() -> Iterator[int?]:
    yield 1
    yield None
    yield 3

def words() -> Iterator[str?]:
    yield "a"
    yield None

def main(stdout: Stdout):
    stdout.print([number for number in numbers()])
    stdout.print(list(numbers()), list(words()))
    stdout.print([number else 0 for number in numbers()], [word else "-" for word in words()])
"#,
    )
}

/// A generator made in one place and read in another keeps what it captured: one returned from a
/// function, one held before it's read, and one made each time round a loop.
#[test]
fn generators_kept_for_later_match_what_was_pinned() -> std::io::Result<()> {
    if !ready() {
        return Ok(());
    }
    same_as_expected_in_both_builds(
        "kept_generators",
        r#"def joined(parts: Iterator[str]) -> str:
    mut whole = ""
    for part in parts:
        whole = whole + part
    return whole

def words_of(word: str, times: int) -> Iterator[str]:
    return (word for _ in range(times))

def later(word: str) -> Iterator[str]:
    made = word + "!"
    return (made for _ in range(2))

def main(stdout: Stdout):
    small = "ab"
    held = words_of(small, times=3)
    stdout.print("before")
    stdout.print(joined(held), joined(later("hey")))
    mut gens: list[str] = []
    for word in ["p", "qq"]:
        gens.append(joined(word for _ in range(2)))
    stdout.print(gens)
    mut total = 0
    for k in range(3):
        total += sum(k for _ in range(2))
    stdout.print(total)
"#,
    )
}

/// A generator made for a loop goes when the loop does, letting go of what it's holding right
/// then, while one with a name lasts as long as the name, and returning out of the loop lets go
/// of it before the caller goes on.
#[test]
fn a_generator_left_partway_closes_as_pinned() -> std::io::Result<()> {
    if !ready() {
        return Ok(());
    }
    same_as_expected(
        "generator_left",
        r#"struct Door:
    out: Stdout
    name: str

def holding(out: Stdout, name: str) -> Iterator[int]:
    door = Door(out=out, name=name)
    yield 1
    yield 2

def leaves_early(out: Stdout):
    for n in holding(out, "made for the loop"):
        out.print("got", n)
        break
    out.print("left the loop")

def named(out: Stdout):
    kept = holding(out, "with a name")
    for n in kept:
        out.print("got", n)
        break
    out.print("left the second loop")

def finishes(out: Stdout):
    for n in holding(out, "run to its end"):
        out.print("got", n)
    out.print("left the third loop")

def returns_from_it(out: Stdout) -> int:
    for n in holding(out, "returned from"):
        return n
    return 0

def main(stdout: Stdout):
    leaves_early(stdout)
    stdout.print("next")
    named(stdout)
    stdout.print("next")
    finishes(stdout)
    stdout.print(returns_from_it(stdout))
"#,
    )
}

#[test]
fn generators_and_results_match_what_was_pinned() -> std::io::Result<()> {
    if !ready() {
        return Ok(());
    }
    same_as_pinned(
        "generators",
        r#"error Fault:
    reason: str

def count_up(limit: int) -> Iterator[int]:
    mut at = 0
    while at < limit:
        yield at
        at += 1

def words(count: int) -> Iterator[str]:
    for at in range(count):
        yield f"w{at}"

def odd_squares(numbers: Iterator[int]) -> Iterator[int]:
    for n in numbers:
        if n % 2 == 1:
            yield n * n

def running(numbers: Iterator[int]) -> Iterator[int]:
    mut total = 0
    for at, n in enumerate(numbers):
        total += n + at
        yield total

def first_over(limit: int, over: int) -> int:
    for n in odd_squares(count_up(limit)):
        if n > over: return n
    return 0

def half(n: int) -> int fails Fault:
    if n % 2 == 1: fail Fault(f"{n} is odd")
    return n // 2

def show(n: int) -> str:
    got = half(n) except why:
        case Fault(reason):
            return reason
    return f"half is {got}"

def main(stdout: Stdout):
    stdout.print(sum(n for n in running(odd_squares(count_up(30)))))
    for word in words(3):
        stdout.print(word, len(word))
    stdout.print(first_over(100, over=50), first_over(5, over=50))
    kept = words(4)
    mut joined = ""
    for word in kept:
        joined += word
    stdout.print(joined)
    stdout.print(show(10), show(7), half(10).expect("ten is even"))
    names = ["a", "b"]
    stdout.print(f"{[1, 2]} and {names}")
"#,
    )?;
    // The whole message, as it points at the generator and says what to do.
    same_as_pinned(
        "twice",
        "def count_up(limit: int) -> Iterator[int]:\n    mut at = 0\n    while at < limit:\n        yield at\n        at += 1\n\ndef total(numbers: Iterator[int]) -> int:\n    mut subtotal = 0\n    for n in numbers:\n        subtotal += n\n    return subtotal\n\ndef main(stdout: Stdout):\n    numbers = count_up(3)\n    for _ in range(2):\n        stdout.print(total(numbers))\n",
    )?;
    same_as_pinned(
        "expect",
        "error Fault:\n    reason: str\n\ndef half(n: int) -> int fails Fault:\n    if n % 2 == 1: fail Fault(\"odd\")\n    return n // 2\n\ndef main(stdout: Stdout):\n    stdout.print(half(4).expect(\"four is even\"))\n    stdout.print(half(3).expect(\"three is even\"))\n",
    )
}

/// A list read on each turn of a loop is kept for every turn, though its last read is inside it,
/// and one replaced on each turn, `current = longer`, is kept until it's replaced.
#[test]
fn a_value_read_in_a_loop_is_kept_for_every_turn() -> std::io::Result<()> {
    if !ready() {
        return Ok(());
    }
    read_until_its_last_use("read_in_a_loop", READ_IN_A_LOOP, "w0\n11 4 c0\nw1\n11 4 c1\nw2\n11 4 c2\n")
}

const READ_IN_A_LOOP: &str = r#"def main(stdout: Stdout):
    rounds = 3
    for round in range(rounds):
        words = [f"w{round}", "bb", "ccc"]
        mut total = 0
        for at in range(5):
            total += len(words[at % 3])
            if at == 4:
                stdout.print(words[0])
        mut current = [f"c{round}"]
        mut steps = 0
        while steps < 3:
            longer = current + [f"s{steps}"]
            current = longer
            steps += 1
        stdout.print(total, len(current), current[0])
"#;

/// A program of ordinary generics, each used with a few types, asks for more than 2,000 copies of
/// them, as one of about 53,000 lines does, and builds and runs. Past 2,000 the copies were
/// refused, and the build stopped at a call that "doesn't say what its types stand for", where
/// `fennec check` said nothing (#1896). Built as a release, which builds it in a few seconds where
/// a cold dev build takes ten times as long: the copies are made the same way in both.
#[test]
fn a_program_asking_for_thousands_of_generic_copies_builds_and_runs() -> std::io::Result<()> {
    if !ready() {
        return Ok(());
    }
    let (generics, parts) = (800, 8);
    let mut source = String::new();
    for at in 0..generics {
        let _ = writeln!(source, "def kept_{at}[T](value: T) -> T:\n    return value\n");
    }
    for part in 0..parts {
        let _ = writeln!(source, "def part_{part}() -> int:\n    mut total = 0");
        for at in (part * generics / parts)..((part + 1) * generics / parts) {
            let _ = writeln!(
                source,
                "    total += kept_{at}({at}) + len(kept_{at}(\"some text\")) + len(kept_{at}([{at}, {at}]))"
            );
        }
        source.push_str("    return total\n\n");
    }
    let parts_added: Vec<String> = (0..parts).map(|part| format!("part_{part}()")).collect();
    let _ = writeln!(source, "def main(stdout: Stdout):\n    stdout.print({})", parts_added.join(" + "));
    let total: usize = (0..generics).map(|at| at + "some text".len() + 2).sum();
    let dir = folder("thousands_of_copies")?;
    let (program, executable) = (dir.join("copies.fen"), dir.join("copies"));
    std::fs::write(&program, &source)?;
    let built = crate::executables::fennec_command()
        .args(["build", "--release"])
        .arg(&program)
        .arg("-o")
        .arg(&executable)
        .env("FENNEC_HOME", &dir)
        .output_before(FENNEC_DEADLINE)?;
    assert!(built.status.success(), "{}", String::from_utf8_lossy(&built.stderr));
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

/// A loop over a variable's field borrows the list while nothing changes the variable, so what
/// changes it next finds the list with one owner: a `ref` function changing the items, then a
/// plain loop reading them, round after round, copies nothing.
#[test]
fn a_loop_over_a_variables_field_leaves_it_alone_for_the_next_change() -> std::io::Result<()> {
    if !ready() {
        return Ok(());
    }
    let counts = counts_of(
        "loop_over_field",
        "struct Enemy:\n    hp: int\n    x: float\n\nstruct World:\n    enemies = list[Enemy]()\n\ndef step(ref world: World, dt: float):\n    for ref enemy in world.enemies:\n        enemy.x += dt\n        enemy.hp -= 1\n\ndef main(stdout: Stdout):\n    mut world = World()\n    for n in range(1000):\n        world.enemies.append(Enemy(hp=n, x=0.0))\n    mut total = 0\n    for _ in range(100):\n        step(ref world, 0.5)\n        for enemy in world.enemies:\n            total += enemy.hp\n    stdout.print(total)\n",
    )?;
    assert!(counts.starts_with("copies 0 "), "{counts}");
    Ok(())
}

/// What a borrowed field can't outlast: the variable written while the loop runs, given away
/// before it's done, or the list grown from inside the loop. Each still says what it did.
#[test]
fn a_loop_over_a_variables_field_sees_the_variable_change() -> std::io::Result<()> {
    if !ready() {
        return Ok(());
    }
    same_as_expected_in_both_builds(
        "loop_over_changing_field",
        r#"struct Bag:
    items = list[int]()
    name = "bag"

def grow(ref bag: Bag):
    bag.items.append(len(bag.items))

def rename(ref bag: Bag, by: int):
    bag.name = f"{bag.name}-{by}"

def main(stdout: Stdout):
    mut bag = Bag()
    for i in range(5):
        bag.items.append(i)
    mut seen = []
    for item in bag.items:
        seen.append(item)
        if item == 2:
            bag = Bag(items=[7, 8], name="other")
    stdout.print(seen, bag.items, bag.name)
    mut more = Bag(items=[1, 2, 3])
    held = more.items
    mut other = more
    other = Bag(items=[9])
    junk = [40, 50, 60]
    for item in held:
        stdout.print(item, len(other.items), junk[0])
    mut grown = Bag(items=[1, 2])
    for item in grown.items:
        stdout.print(item, grown.items)
    grow(ref grown)
    grown.items.append(30)
    stdout.print(grown.items)
    mut renamed = Bag(items=[4, 5])
    for item in renamed.items:
        renamed.name = f"{renamed.name}{item}"
        rename(ref renamed, item)
    renamed.items[0] = 100
    stdout.print(renamed.name, renamed.items)
"#,
    )
}

/// `for at, item in enumerate(list)` makes no pairs when the list stays as it is, and still does
/// when the pairs are kept, looked at whole, or the list grows while it's gone through.
#[test]
fn enumerates_match_what_was_pinned() -> std::io::Result<()> {
    if !ready() {
        return Ok(());
    }
    let source = r#"def total(names: list[str]) -> int:
    mut subtotal = 0
    for at, name in enumerate(names):
        subtotal += at * len(name)
    return subtotal

def main(stdout: Stdout):
    names = ["fox", "kit", "den"]
    stdout.print(total(names))
    for at, name in enumerate(names):
        if at > 0:
            stdout.print(at, name)
    pairs = enumerate(names)
    stdout.print(len(pairs), pairs[1])
    mut grow = [1, 2, 3]
    grow_before = grow
    for at, n in enumerate(grow_before):
        grow.append(n + at)
    stdout.print(grow)
    for at, word in enumerate(["a", "b"]):
        kept = (at, word)
        stdout.print(kept)
"#;
    for (name, how) in [("enumerates", &[][..]), ("enumerates_release", &["--release"][..])] {
        let (ours, wanted) = both_built(name, source, how)?;
        assert_eq!(ours, wanted);
    }
    Ok(())
}
/// `sum`, `any`, `all`, `max` and `min` go through a set, a dict's keys or a string's characters
/// where they are, as a loop over a dict's `keys()` does, with no list made. `max` of an empty set
/// stops the program as `max` of an empty list does. Each checked, and stopped the build: "it calls
/// `max`, which the compiler can't build yet" or "it goes through a Dict(Int, Nothing) as if a list".
#[test]
fn sum_any_all_max_and_min_go_through_a_set_a_dict_or_a_string_where_it_is() -> std::io::Result<()> {
    if !ready() {
        return Ok(());
    }
    let (name, source) = (
        "folded_in_place",
        r#"def main(stdout: Stdout):
    seen = {3, 1, 2}
    counts = {"b": 2, "a": 1, "c": 3}
    stdout.print(max(seen), min(seen), sum(seen), sum(seen, start=10))
    stdout.print(any({False}), any({False, True}), all({True, False}), all(set[bool]()))
    stdout.print(max(counts), min(counts), max("hello"), min("hello"), max("ab", "cd"), min("zz", "a"))
    halves = {0.5, 0.25}
    stdout.print(sum(halves), sum({1: "one", 2: "two"}))
"#,
    );
    prints_in_both_builds(name, source, "3 1 6 16\nFalse True False True\nc a o e cd a\n0.75 3\n")?;
    assert!(counts_of(name, source)?.ends_with(" live 0"), "{name}");
    let dir = folder("max_of_an_empty_set")?;
    let program = dir.join("empty.fen");
    let empty = "def main(stdout: Stdout, args: Args):\n    mut seen = {1}\n    seen.discard(len(args) + 1)\n    stdout.print(max(seen))\n";
    std::fs::write(&program, empty)?;
    let executable = dir.join("empty");
    let built = fennec(&["build", &program.to_string_lossy(), "-o", &executable.to_string_lossy()], &dir)?;
    assert!(built.status.success(), "{}", String::from_utf8_lossy(&built.stderr));
    let ran = Command::new(&executable).output_within()?;
    std::fs::remove_dir_all(&dir)?;
    let said = String::from_utf8_lossy(&ran.stderr);
    assert_eq!(ran.status.code(), Some(1), "{said}");
    assert!(said.contains("`max` of an empty list"), "{said}");
    Ok(())
}

/// `reversed`, `zip`, `enumerate`, and `max` and `min` by a key or of floats, go through a set, a
/// dict's keys or a string's characters as a list of them, made for each call. Each checked, and
/// stopped the build: "an `enumerate` of something else" or "it goes through a Str as if a list".
#[test]
fn reversed_zip_enumerate_and_keyed_max_go_through_a_set_a_dict_or_a_string() -> std::io::Result<()> {
    if !ready() {
        return Ok(());
    }
    let (name, source) = (
        "walked_as_lists",
        r#"def main(stdout: Stdout):
    seen = {3, 1, 2}
    counts = {"b": 2, "a": 1, "c": 3}
    stdout.print(list(reversed(seen)), list(reversed(counts)))
    stdout.print(max(seen, key=(number) => -number), min(counts, key=(key) => counts.get(key) else 0))
    stdout.print(max({0.5, 2.5}), min({0.5, 2.5}))
    for at, value in enumerate(seen):
        stdout.print(at, value)
    for at, key in enumerate(counts):
        stdout.print(at, key)
    for letter, number in zip("ab", seen):
        stdout.print(letter, number)
    for key, number in zip(counts, [10, 20, 30]):
        stdout.print(key, number)
"#,
    );
    let wanted = "[2, 1, 3] [\"c\", \"a\", \"b\"]\n1 a\n2.5 0.5\n0 3\n1 1\n2 2\n0 b\n1 a\n2 c\na 3\nb 1\nb 10\na 20\nc 30\n";
    prints_in_both_builds(name, source, wanted)?;
    assert!(counts_of(name, source)?.ends_with(" live 0"), "{name}");
    Ok(())
}

/// A pool of workers the runtime can't make is said, once, never left silent (runtime exhaustion
/// audit, 2026-11-20). Asking for 20,000 workers makes the most there are, 256, saying so, where
/// it spent a minute and a gigabyte starting them. A pool the system can't give polls for, under
/// a limit of 24 open files, says why, and `parallel` still gives its answer, running its ranges one
/// after another. A loop of 100,000 items, so it's worth a pool at all.
#[test]
fn a_pool_smaller_than_asked_for_says_why() -> std::io::Result<()> {
    if !ready() || !crate::executables::threads_runtime_built() {
        return Ok(());
    }
    let dir = folder("pool-says-why")?;
    let program = dir.join("squares.fen");
    std::fs::write(
        &program,
        "def main(stdout: Stdout):\n    squares = [x * x for x in parallel(range(100000))]\n    stdout.print(sum(squares))\n",
    )?;
    let executable = dir.join("squares");
    let built = fennec(&["build", &program.to_string_lossy(), "-o", &executable.to_string_lossy()], &dir)?;
    assert!(built.status.success(), "{}", String::from_utf8_lossy(&built.stderr));
    let said = |ran: &Output| {
        (String::from_utf8_lossy(&ran.stdout).into_owned(), String::from_utf8_lossy(&ran.stderr).into_owned())
    };
    let many = said(&Command::new(&executable).env("FENNEC_THREADS", "20000").output_within()?);
    assert_eq!(
        many,
        (
            "333328333350000\n".to_owned(),
            "warning: FENNEC_THREADS asks for 20000 workers, more than the 256 the runtime makes, so it makes \
             256\n"
                .to_owned()
        )
    );
    if cfg!(unix) {
        let starved = said(
            &Command::new("sh")
                .args(["-c", "ulimit -n 24 && exec \"$0\"", &executable.to_string_lossy()])
                .env("FENNEC_THREADS", "64")
                .output_within()?,
        );
        assert_eq!(starved.0, "333328333350000\n", "{}", starved.1);
        assert!(starved.1.starts_with("warning: couldn't start the runtime's 64 workers: "), "{}", starved.1);
        assert!(
            starved.1.ends_with(
                "; `parallel` runs its ranges one after another, and `launch` has nothing to run a task on\n"
            ),
            "{}",
            starved.1
        );
    }
    std::fs::remove_dir_all(&dir)?;
    Ok(())
}

/// Rows read into a struct refuse two columns of the same name, as JSON and TOML refuse a field
/// given twice, rather than one silently taking the other's place.
#[test]
fn rows_refuse_two_columns_for_one_field() -> std::io::Result<()> {
    if !ready() {
        return Ok(());
    }
    let printed = printed_by(
        "sql_twice",
        r#"from std import sql
from std.sql import SqlRows

struct Entry:
    size: int

def main(stdout: Stdout):
    rows = SqlRows(columns=["size", "size"], kinds=[1, 1], at=[0, 1], ints=[1, 2], floats=[], texts=[], blobs=[])
    found = sql.rows_as[Entry](rows) except .Constraint() | .Busy() | .Column() | .Failed():
        stdout.print("refused")
        return
    stdout.print("read", found)
"#,
    )?;
    assert_eq!(printed, "refused\n");
    Ok(())
}

/// `reserve(n)` makes room for `n` more than a list holds, as Rust's `Vec::reserve` does, so
/// adding `n` items after it never grows. It once made room for `n` in all: one holding 4 that
/// reserved 20 had room for 20, not 24, and one holding 20 that reserved 20 got none.
#[test]
fn a_list_reserves_room_for_that_many_more() -> std::io::Result<()> {
    if !ready() {
        return Ok(());
    }
    let printed = printed_by(
        "list_reserve",
        "def main(stdout: Stdout):
    mut squares: list[int] = []
    for i in range(4):
        squares.append(i * i)
    squares.reserve(20)
    stdout.print(squares.capacity() >= len(squares) + 20, squares.capacity())
    # Adding the 20 leaves its room as it was.
    mut room = squares.capacity()
    for i in range(20):
        squares.append(i)
    stdout.print(len(squares), squares.capacity() == room)
    # It holds 24 now, and reserving 20 more makes room for 44, where it once made none.
    squares.reserve(20)
    stdout.print(squares.capacity() >= len(squares) + 20)
    # Room it already has is left alone.
    room = squares.capacity()
    squares.reserve(3)
    stdout.print(squares.capacity() == room, squares[23])
",
    )?;
    assert_eq!(printed, "True 24\n24 True\nTrue\nTrue 19\n");
    Ok(())
}

/// A constant is kept for the whole run whatever kind of value it is, and never counted as left
/// over. A string worked out into a block, an optional held as one word and an optional string
/// were kept with an owner but not marked as living for the run, so each ended a run as a block
/// left: 3 for this program, which is `examples/constants_kept.fen`. A list, a dict, a boxed
/// value and anything held in place were marked already. Its constants can't fail, so a program
/// that uses `parallel` keeps them too, and it reads them in a `parallel` loop as well.
#[test]
fn a_constant_of_any_kind_is_kept_for_the_run_and_never_left_over() -> std::io::Result<()> {
    if !ready() || !crate::executables::threads_runtime_built() {
        return Ok(());
    }
    let (source, wanted) = (
        include_str!("../../../../examples/constants_kept.fen"),
        include_str!("../../../../examples/constants_kept.out"),
    );
    prints_in_both_builds("constants_kept", source, wanted)?;
    assert!(counts_of("constants_kept_counts", source)?.ends_with(" live 0"));
    Ok(())
}

/// Optional strings going into a list, whose items hold an optional as an enum.
/// A loop sees what its body gave a name: the checker used to say what the name
/// held before the loop, and LLVM folded `is None` on that.
#[test]
fn a_loop_tests_what_its_body_gave_a_name() -> std::io::Result<()> {
    if !ready() {
        return Ok(());
    }
    let source = r#"struct Box:
    v: int

def main(stdout: Stdout):
    mut x: int? = None
    for n in range(3):
        if x is None:
            stdout.print("none", n)
            x = n
        else:
            stdout.print("some", n)
    stdout.print(x)
    mut inferred = None
    for n in range(3):
        if inferred is None:
            stdout.print("no box", n)
            inferred = Box(v=n)
        else:
            stdout.print("box", n)
    stdout.print(inferred)
    mut text = None
    mut i = 0
    while text is None:
        stdout.print("no text", i)
        i += 1
        if i == 3:
            text = "a"
    stdout.print(text)
    mut nested: int? = None
    for a in range(2):
        for b in range(2):
            stdout.print(nested is None, a, b)
        nested = a
    stdout.print(nested)
"#;
    same_as_pinned("a_loop_tests_what_its_body_gave_a_name", source)
}

/// The same when the body gives it a value only some of the time, or leaves early.
#[test]
fn a_loop_tests_what_a_path_through_its_body_gave_a_name() -> std::io::Result<()> {
    if !ready() {
        return Ok(());
    }
    let source = r#"def fill(ref slot: int?):
    slot = 7

def main(stdout: Stdout):
    mut inner: int? = None
    for a in range(2):
        stdout.print(inner is None, a)
        for b in range(2):
            inner = b
    mut branch: int? = None
    for at in range(3):
        if branch is not None:
            stdout.print(branch + 1, at)
        if at == 0:
            branch = 5
    mut left: int? = None
    for at in range(4):
        if left is not None:
            stdout.print("left", left, at)
            break
        if at == 1:
            left = at
    mut skipped: int? = None
    for at in range(4):
        if skipped is None:
            if at == 1:
                skipped = at
            continue
        stdout.print("skipped", skipped, at)
    mut matched: int? = None
    for at in range(3):
        match at:
            case 0:
                stdout.print(matched is None)
            case _:
                stdout.print(matched is None)
                matched = at
    mut passed: int? = None
    for at in range(2):
        stdout.print(passed is None, at)
        fill(ref passed)
    mut shown: int? = None
    for at in range(2):
        def show(stdout: Stdout):
            stdout.print("in", at)
        show(stdout)
        stdout.print(shown is None)
        shown = at
"#;
    same_as_pinned("a_loop_tests_what_a_path_through_its_body_gave_a_name", source)
}

/// The other way round, a name that starts with a value and is given None.
#[test]
fn a_loop_tests_a_name_its_body_gave_none() -> std::io::Result<()> {
    if !ready() {
        return Ok(());
    }
    let source = r#"struct Held:
    x: int?

    def clear(ref self):
        self.x = None

def clear(ref slot: int?):
    slot = None

def main(stdout: Stdout):
    mut direct: int? = 1
    for at in range(3):
        stdout.print(direct is None, at)
        direct = None
    stdout.print(direct)
    mut changed: int? = 1
    mut count = 0
    while count < 3:
        if changed is None:
            stdout.print("none", count)
        else:
            stdout.print("some", count)
        changed = None
        count += 1
    mut outer: int? = 1
    for a in range(2):
        for b in range(2):
            stdout.print(outer is None, a, b)
        outer = None
    mut branch: int? = 1
    for at in range(3):
        stdout.print(branch is None, at)
        if at == 1:
            branch = None
    mut left: int? = 1
    for at in range(3):
        stdout.print(left is None, at)
        left = None
        if at == 1:
            break
        left = 2
    stdout.print(left)
    mut skipped: int? = 1
    for at in range(3):
        stdout.print(skipped is None, at)
        skipped = None
        if at == 0:
            continue
        skipped = 2
    mut matched: int? = 1
    for at in range(3):
        match at:
            case 0:
                stdout.print(matched is None)
            case _:
                stdout.print(matched is None)
                matched = None
    mut passed: int? = 1
    for at in range(2):
        stdout.print(passed is None, at)
        clear(ref passed)
    mut field = Held(x=1)
    for at in range(2):
        stdout.print(field.x is None, at)
        field.x = None
    mut method = Held(x=1)
    for at in range(2):
        stdout.print(method.x is None, at)
        method.clear()
"#;
    same_as_pinned("a_loop_tests_a_name_its_body_gave_none", source)
}

/// A `for ref` over structs of plain values changes each where it is in its list. A list shared
/// before the loop keeps what it had, an item copied out of the loop keeps what it was then, and an
/// item written anew from its own fields is made whole before any of it is written over. What's
/// changed before a `break`, a `continue`, a `return` or a `fail` stays, that item's change
/// included.
#[test]
fn a_struct_changed_where_it_is_in_its_list_is_the_only_one_changed() -> std::io::Result<()> {
    if !ready() {
        return Ok(());
    }
    prints_built_checking_proofs_too(
        "changed_in_place",
        r"error Stopped:
    at: int

struct Spot:
    x: int
    y: int
    on = False

def shown(spots: list[Spot]) -> list[int]:
    return [spot.x * 100 + spot.y * 10 + int(spot.on) for spot in spots]

def fresh() -> list[Spot]:
    return [Spot(x=at, y=at + 4) for at in range(4)]

def bump(ref spot: Spot, by: int):
    spot.x += by

def until(ref spots: list[Spot], stop: int) -> int:
    for ref spot in spots:
        spot.on = True
        if spot.x == stop:
            return spot.y
    return -1

def failing(ref spots: list[Spot], stop: int) -> int fails Stopped:
    for ref spot in spots:
        bump(ref spot, 5)
        if spot.x == stop:
            fail Stopped(at=spot.y)
    return -1

def main(stdout: Stdout):
    mut spots = fresh()
    before = spots
    for ref spot in spots:
        spot.x += 1
    stdout.print(shown(spots), shown(before))

    mut turned = fresh()
    for ref spot in turned:
        spot = Spot(x=spot.y, y=spot.x, on=spot.x > spot.y)
    stdout.print(shown(turned))

    mut some = fresh()
    mut kept = list[Spot]()
    for ref spot in some:
        if spot.x == 1:
            spot.y = 0
            continue
        kept.append(spot)
        spot.x = 9
        kept.append(spot)
        if spot.y == 6:
            break
    stdout.print(shown(some), shown(kept))

    mut left = fresh()
    stdout.print(until(ref left, 2), shown(left))
    mut failed = fresh()
    why = failing(ref failed, 6) except Stopped(at): at
    stdout.print(why, shown(failed))

    mut none = list[Spot]()
    for ref spot in none:
        spot.x = 1
    stdout.print(shown(none))
",
        "[140, 250, 360, 470] [40, 150, 260, 370]\n[400, 510, 620, 730]\n[940, 100, 960, 370] [40, 940, 260, 960]\n6 [41, 151, 261, 370]\n5 [540, 650, 260, 370]\n[]\n",
    )
}

/// Only a loop over a list of plain structs changes them where they are. An item taken out by a
/// name outside such a loop, an array's struct, one holding text, an array in a list, one in a
/// struct, and a list a lock may have to put back each go the other way, and end the same: what's
/// changed is changed, a copy made before keeps what it had, and a failure under a lock undoes it.
#[test]
fn an_item_not_changed_where_it_is_ends_the_same() -> std::io::Result<()> {
    if !ready() {
        return Ok(());
    }
    prints_built_checking_proofs_too(
        "not_changed_in_place",
        NOT_CHANGED_IN_PLACE,
        "[104, 205, 306, 407] [4, 105, 206, 307]\n[107, 205, 706, 407] 18 [207, 305, 806, 507]\n[6, 7, 8] [1, 2, 3]\n[\"1\", \"a2\", \"aa3\"] [\"\", \"a\", \"aa\"]\n[55, 55] [0, 0]\n[462, 462]\n52 [4, 105, 206, 307]\n100 [4, 105, 206, 307]\n",
    )
}

const NOT_CHANGED_IN_PLACE: &str = r#"error Refused:
    code: int

struct Spot:
    x: int
    y: int

struct Named:
    name: str
    x: int

struct Box:
    cells: array[int, 3]
    at: int

def shown(spots: list[Spot]) -> list[int]:
    return [spot.x * 100 + spot.y for spot in spots]

def fresh() -> list[Spot]:
    return [Spot(x=at, y=at + 4) for at in range(4)]

def plain(ref spots: list[Spot]):
    for ref spot in spots:
        spot.x += 1

def one(ref spots: list[Spot], at: int):
    mut spot = spots[at]
    if spot.x > 1:
        spot.x = 7
    else:
        spot.y = 7
    spots[at] = spot

def reading(ref spots: list[Spot]) -> int:
    mut total = 0
    for at, ref spot in enumerate(spots):
        spot.x += 1
        total += spots[at].x
    return total

def in_array(ref some: array[Spot, 3]):
    for ref spot in some:
        spot.x += 5

def named(ref names: list[Named]):
    for ref one in names:
        one.x += 1
        one.name = f"{one.name}{one.x}"

def grids(ref all: list[array[int, 3]]):
    for ref grid in all:
        grid[1] = 5
        grid[0] += grid[1]

def boxes(ref all: list[Box]):
    for ref box in all:
        box.cells[box.at] = 4
        box.at += 1
        box.cells[box.at] = 6

def refused(held: shared list[Spot], at: int) -> int fails Refused:
    lock held as ref now:
        now.append(Spot(x=0, y=0))
        for ref spot in now:
            spot.x += 50
            if spot.x == at + 50:
                fail Refused(code=spot.x)
        now.append(Spot(x=0, y=1))
        for ref spot in now:
            spot.x += 50
            if spot.x == at + 50:
                fail Refused(code=spot.x)
    return 0

def main(stdout: Stdout):
    mut spots = fresh()
    before = spots
    plain(ref spots)
    stdout.print(shown(spots), shown(before))
    one(ref spots, 0)
    one(ref spots, 2)
    stdout.print(shown(spots), reading(ref spots), shown(spots))
    mut some: array[Spot, 3] = [Spot(x=1, y=2), Spot(x=2, y=2), Spot(x=3, y=2)]
    earlier = some
    in_array(ref some)
    stdout.print([spot.x for spot in some], [spot.x for spot in earlier])
    mut names = [Named(name="a" * at, x=at) for at in range(3)]
    kept = names
    named(ref names)
    stdout.print([one.name for one in names], [one.name for one in kept])
    mut all = [array[int, 3]() for _ in range(2)]
    whole = all
    grids(ref all)
    stdout.print([grid[0] * 10 + grid[1] for grid in all], [grid[0] for grid in whole])
    mut held = [Box(cells=array[int, 3](), at=1) for _ in range(2)]
    boxes(ref held)
    stdout.print([box.cells[1] * 100 + box.cells[2] * 10 + box.at for box in held])
    shared locked = fresh()
    for at in [2, 50]:
        lone = refused(locked, at) except Refused(code): code
        lock locked as now:
            stdout.print(lone, shown(now))
"#;

/// A generator's own `stop` or `item` was the one the compiler ends its loop or keeps its items in
/// by the same name, once it was copied into a loop with a `break`, or an `any(...)`: `if stop:` in
/// it read whether the loop had ended.
#[test]
fn a_generators_names_are_apart_from_the_compilers_own() -> std::io::Result<()> {
    if !ready() {
        return Ok(());
    }
    prints_holding_nothing(
        "a_generators_names_are_its_own",
        include_str!("../fixtures/a_generators_names_are_its_own.fen"),
        include_str!("../fixtures/a_generators_names_are_its_own.out"),
    )
}

/// `grid[at] = row` was made to hold what the type's own `[]` gives, not what its `[]=` takes, so a
/// type where the two differ, as `Row?` and `Row`, passed the check and didn't build.
#[test]
fn an_item_is_written_as_what_a_types_own_set_takes() -> std::io::Result<()> {
    if !ready() {
        return Ok(());
    }
    prints_holding_nothing(
        "an_item_written_as_its_own_type",
        include_str!("../fixtures/an_item_written_as_its_own_type.fen"),
        include_str!("../fixtures/an_item_written_as_its_own_type.out"),
    )
}

/// A loop over `zip` of two lists reads both where they are, with no list of pairs made, and a
/// `sum` of floats over one adds as it does over a list. Every kind of item, either list the
/// shorter, each way out of the loop, and a list changed while a loop goes through it as it was.
/// What a sum goes over is worked out before its `start`, as it's written first.
#[test]
fn two_lists_are_gone_through_side_by_side() -> std::io::Result<()> {
    if !ready() {
        return Ok(());
    }
    prints_holding_nothing(
        "two_lists_side_by_side",
        include_str!("../fixtures/two_lists_side_by_side.fen"),
        include_str!("../fixtures/two_lists_side_by_side.out"),
    )
}

/// A loop that looks through structs and keeps the one it was after, in a name, a list, an optional
/// or a case, or gives it back, only borrows the others, and what it kept stays as it was: when the
/// list changes under it, when the list goes as the function ends, and when a field is written from
/// itself, where the item is taken out to change it. That last came out as an empty list.
#[test]
fn an_item_kept_by_a_loop_stays_as_it_was() -> std::io::Result<()> {
    if !ready() {
        return Ok(());
    }
    prints_holding_nothing(
        "an_item_kept_by_a_loop",
        include_str!("../fixtures/an_item_kept_by_a_loop.fen"),
        include_str!("../fixtures/an_item_kept_by_a_loop.out"),
    )
}
