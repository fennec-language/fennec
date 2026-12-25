//! Structs, enums, unions, optionals, tuples and generics: what each holds, natively and in place.

use std::path::Path;
use std::process::Command;

use crate::executables::Within;

use super::common::{
    SHARED_LEAVES_TREE, both_built, count, counts_of, cpu_with_the_sanitizers_cost, fennec, folder, outcome,
    printed_by, prints_built_checking_proofs_too, prints_holding_nothing, prints_in_both_builds,
    prints_with_nothing_left_within, ready, same_as_expected_in_both_builds, same_as_pinned,
};

/// A struct's field defaulting to an empty list, dict or set reads one made once, so a value
/// nothing writes to makes no block: a thousand more values built and only read make exactly as
/// many blocks as ten, on one thread and on four. Each default made a block of its own for every
/// value, two for every HTTP response.
///
/// What's written goes nowhere else. A value written to gets a block of its own at the first
/// write, with the values built before and after it still empty, as are a second holder of the
/// same value, a default that's a struct with defaults of its own, each copy of a generic struct,
/// an enum case's and an error's, a value changed under a lock that fails, and values built and
/// written on a task while `main` writes its own. Nothing is left at the end.
#[test]
fn a_field_defaulting_to_an_empty_collection_makes_nothing_until_written() -> std::io::Result<()> {
    if !ready() || !crate::executables::threads_runtime_built() {
        return Ok(());
    }
    let dir = folder("empty_defaults_shared")?;
    let program = dir.join("empty_defaults_shared.fen");
    std::fs::write(&program, include_str!("../fixtures/workers/empty_defaults_shared.fen"))?;
    let (program, executable) = (program.to_string_lossy().into_owned(), dir.join("empty_defaults_shared"));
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
            let mut made_by = Vec::new();
            for made in ["10", "1010"] {
                let ran = Command::new(&executable)
                    .arg(made)
                    .env("FENNEC_COUNTS", "1")
                    .env("FENNEC_THREADS", threads)
                    .output_within()?;
                let printed = String::from_utf8_lossy(&ran.stdout).into_owned();
                let wanted = include_str!("../fixtures/workers/empty_defaults_shared.out");
                assert_eq!(printed, wanted, "{how:?}, {threads} threads, {made} made");
                let errors = String::from_utf8_lossy(&ran.stderr).into_owned();
                let counts = errors.lines().find(|line| line.starts_with("copies ")).unwrap_or_default();
                assert!(counts.ends_with(" live 0"), "{how:?}, {threads} threads, {made} made: {counts}");
                made_by.push((count(counts, "allocations"), count(counts, "copies")));
            }
            assert!(made_by.iter().all(|(blocks, _)| blocks.is_some()), "{how:?}: {made_by:?}");
            assert_eq!(
                made_by.first(),
                made_by.last(),
                "{how:?}, {threads} threads: the blocks made and the copies, with 10 values only read and with 1010"
            );
        }
    }
    std::fs::remove_dir_all(&dir)?;
    Ok(())
}

/// A field of an optional struct the checker narrowed with `is not None` changes where the
/// optional is held (#2255): a plain local, the item of a `for ref` over a list or an array of
/// optionals, a field of a struct inside the optional, and an item of a narrowed optional list.
/// What's around it stays as it was, and an item that's `None` is passed over.
#[test]
fn a_narrowed_optionals_field_changes_where_the_optional_is_held() -> std::io::Result<()> {
    if !ready() {
        return Ok(());
    }
    prints_in_both_builds(
        "narrowed_optional_field_changed",
        NARROWED_OPTIONAL_FIELD_CHANGED,
        "Cell(health=16)\n[Cell(health=11), None, Cell(health=13)]\n[None, Cell(health=24)]\n\
         Holder(cell=Cell(health=35), name=\"den\")\n[50, 2]\n",
    )
}

const NARROWED_OPTIONAL_FIELD_CHANGED: &str = r#"struct Cell:
    health = 0

struct Holder:
    cell: Cell
    name: str

def main(stdout: Stdout):
    mut slot: Cell? = Cell(health=6)
    if slot is not None:
        slot.health += 10
    stdout.print(slot)
    mut slots: list[Cell?] = [Cell(health=1), None, Cell(health=3)]
    for ref held in slots:
        if held is not None:
            held.health += 10
    stdout.print(slots)
    mut pair: array[Cell?, 2] = [None, Cell(health=4)]
    for ref held in pair:
        if held is not None:
            held.health = held.health + 20
    stdout.print(pair)
    mut holder: Holder? = Holder(cell=Cell(health=5), name="den")
    if holder is not None:
        holder.cell.health += 30
    stdout.print(holder)
    mut counts: list[int]? = [1, 2]
    if counts is not None:
        counts[0] = 50
    stdout.print(counts)
"#;

/// A field of a union the checker narrowed with `is` to one member changes where the union is
/// held: a union given by `ref`, the item of a `for ref` over a list of them, an optional union
/// narrowed with `is not None` and then `is`, and an item of a list in the member. A union holding
/// another member, and an optional holding `None`, stay as they were. Each checked and didn't
/// build: "it changes `.radius` of something else".
#[test]
fn a_narrowed_unions_field_changes_where_the_union_is_held() -> std::io::Result<()> {
    if !ready() {
        return Ok(());
    }
    prints_in_both_builds(
        "narrowed_union_field_changed",
        NARROWED_UNION_FIELD_CHANGED,
        "Square(side=1.0)\nCircle(radius=3.0)\n[Circle(radius=10.0), Square(side=2.0), Circle(radius=30.0)]\n\
         Circle(radius=4.75)\nNone\nBox(items=[7, 2, 3, 4])\n",
    )?;
    let counts = counts_of("narrowed_union_field_changed_counts", NARROWED_UNION_FIELD_CHANGED)?;
    assert!(counts.ends_with(" live 0"), "{counts}");
    Ok(())
}

const NARROWED_UNION_FIELD_CHANGED: &str = r"struct Circle:
    radius: float

struct Square:
    side: float

struct Box:
    items: list[int]

type Shape = Circle | Square

def grow(ref shape: Shape):
    if shape is Circle:
        shape.radius += 1.0

def shrink(ref maybe: Shape?):
    if maybe is not None:
        if maybe is Circle:
            maybe.radius -= 0.25

def main(stdout: Stdout):
    mut shape: Shape = Square(side=1.0)
    grow(ref shape)
    stdout.print(shape)
    mut round: Shape = Circle(radius=2.0)
    grow(ref round)
    stdout.print(round)
    mut shapes: list[Shape] = [Circle(radius=1.0), Square(side=2.0), Circle(radius=3.0)]
    for ref each in shapes:
        if each is Circle:
            each.radius *= 10.0
    stdout.print(shapes)
    mut maybe: Shape? = Circle(radius=5.0)
    shrink(ref maybe)
    stdout.print(maybe)
    mut none: Shape? = None
    shrink(ref none)
    stdout.print(none)
    mut held: Box | Circle = Box(items=[1, 2, 3])
    if len(shapes) > 5:
        held = Circle(radius=1.0)
    if held is Box:
        held.items[0] = 7
        held.items.append(4)
    stdout.print(held)
";

/// A field path checked for `None` stays checked while what changes leaves it as it was (#2267): a
/// change inside it, and one to a field beside it, nested a struct down, and in a `for ref` item,
/// where `None` is passed over. The oracle runs it the same.
#[test]
fn a_checked_field_path_is_changed_inside_where_it_is_held() -> std::io::Result<()> {
    if !ready() {
        return Ok(());
    }
    prints_in_both_builds(
        "checked_field_path_changed",
        CHECKED_FIELD_PATH_CHANGED,
        "35\nHolder(cell=Cell(health=35), name=\"lair\")\nCamp(holder=Holder(cell=Cell(health=70), name=\"lair\"))\n\
         [Holder(cell=Cell(health=34), name=\"lair\"), Holder(cell=None, name=\"empty\")]\n",
    )
}

const CHECKED_FIELD_PATH_CHANGED: &str = r#"struct Cell:
    health = 0

struct Holder:
    cell: Cell?
    name: str

struct Camp:
    holder: Holder

def main(stdout: Stdout):
    mut holder = Holder(cell=Cell(health=5), name="den")
    if holder.cell is not None:
        holder.cell.health += 30
        holder.name = "lair"
        stdout.print(holder.cell.health)
    stdout.print(holder)
    mut camp = Camp(holder=holder)
    if camp.holder.cell is not None:
        camp.holder.cell.health *= 2
    stdout.print(camp)
    mut holders = [holder, Holder(cell=None, name="empty")]
    for ref each in holders:
        if each.cell is not None:
            each.cell.health -= 1
    stdout.print(holders)
"#;

/// A `shared list[int]` given where a `shared list[int?]` goes, and a channel's `Sender[int]`
/// where a `Sender[int?]` goes, are refused by the checker, saying a generic type's arguments are
/// the same on both sides. Before, they checked, and the build stopped later: the first with an
/// internal error asking to be reported, the second with "`main` isn't lowered yet".
#[test]
fn a_shared_value_or_a_channels_end_given_a_wider_type_is_refused_before_the_ir() -> std::io::Result<()> {
    if !ready() {
        return Ok(());
    }
    let dir = folder("handles-exact")?;
    let programs = [
        (
            "shared_wider",
            "def add_missing(numbers: shared list[int?]):\n    lock numbers as ref held:\n        held.append(None)\n    \
             return\n\ndef main(stdout: Stdout):\n    shared numbers = [1, 2]\n    add_missing(numbers)\n    \
             lock numbers as held:\n        stdout.print(held[2] + 1)\n    return\n",
        ),
        (
            "sender_wider",
            "from std.concurrent import Sender, channel\n\ndef send_missing(out: Sender[int?]) -> str:\n    \
             out.send(None) except why:\n        return f\"{why}\"\n    return \"sent\"\n\n\
             def main(stdout: Stdout):\n    with channel[int](4) as numbers:\n        \
             said = send_missing(numbers.sender())\n        got = numbers.receive() else 0\n        \
             stdout.print(said, got + 1)\n    return\n",
        ),
    ];
    for (name, source) in programs {
        let program = dir.join(format!("{name}.fen"));
        std::fs::write(&program, source)?;
        let built =
            fennec(&["build", &program.to_string_lossy(), "-o", &dir.join(name).to_string_lossy()], &dir)?;
        let said = String::from_utf8_lossy(&built.stderr).into_owned();
        assert!(!built.status.success(), "{name} built");
        assert!(
            said.contains("a generic type's arguments have to be the same on both sides"),
            "{name}: {said}"
        );
        assert!(!said.contains("internal error") && !said.contains("isn't lowered yet"), "{name}: {said}");
    }
    std::fs::remove_dir_all(&dir)?;
    Ok(())
}

/// An optional of an optional keeps a `None` inside apart from `None` (#2413): a `None` popped
/// out of a `list[int?]` isn't the list being empty, a generic `T?` of a `Point?` that holds
/// `None` isn't nothing found, and an `Inbox[int?]` hears a `None` that was sent, and goes on to
/// the messages after it, where it once read the message's block as its number and kept it.
#[test]
fn an_optional_of_an_optional_keeps_a_none_inside_apart() -> std::io::Result<()> {
    if !ready() || !crate::executables::threads_runtime_built() {
        return Ok(());
    }
    prints_in_both_builds("nested_optionals", NESTED_OPTIONALS, NESTED_OPTIONALS_PRINTS)?;
    assert!(counts_of("nested_optionals_counts", NESTED_OPTIONALS)?.ends_with(" live 0"));
    Ok(())
}

const NESTED_OPTIONALS: &str = r#"from std.concurrent import Closed, Crashed, Inbox

struct Point:
    x: int

def first_of[T](items: list[T]) -> T?:
    if len(items) == 0:
        return None
    return items[0]

def gather(inbox: Inbox[int?], stdout: Stdout):
    for got in inbox:
        stdout.print("got", got, got is None)

def main(stdout: Stdout) fails Closed | Crashed:
    none_int: int? = None
    mut numbers: list[int?] = [7, none_int]
    first_pop = numbers.pop() else 99
    second_pop = numbers.pop() else 99
    third_pop = numbers.pop() else 99
    stdout.print(first_pop, second_pop, third_pop)
    none_point: Point? = None
    points: list[Point?] = [none_point]
    found = first_of(points)
    stdout.print(found is None, (found else Point(x=1)) is None)
    nothing: list[Point?] = []
    stdout.print(first_of(nothing) is None)
    with launch((inbox) => gather(inbox, stdout))? as sends:
        sends.send(12)?
        sends.send(none_int)?
        sends.send(3)?
    return
"#;

const NESTED_OPTIONALS_PRINTS: &str =
    "None 7 99\nFalse True\nTrue\ngot 12 False\ngot None True\ngot 3 False\n";

/// A local holding an optional of an optional, a generic's `T?` of an `int?`, keeps both levels
/// (#2465): `outer = kept(inner)`, with `inner` a `None` the checker can't see, holds a `None`
/// inside, not `None` itself, and so does one given it again, as a parameter or field already did.
#[test]
fn a_local_optional_of_an_optional_keeps_a_none_it_was_given_inside() -> std::io::Result<()> {
    if !ready() {
        return Ok(());
    }
    prints_in_both_builds("nested_optional_locals", NESTED_OPTIONAL_LOCALS, NESTED_OPTIONAL_LOCALS_PRINTS)
}

const NESTED_OPTIONAL_LOCALS: &str = r#"def kept[T](value: T) -> T?:
    return value

def four() -> int?:
    return 4

def shown(stdout: Stdout, inner: int?, text: str?):
    outer = kept(inner)
    stdout.print(outer is None, (outer else 5) is None)
    mut again = kept(four())
    again = kept(inner)
    stdout.print(again is None, (again else 5) is None)
    words = kept(text)
    stdout.print(words is None, (words else "none") is None)

def main(stdout: Stdout):
    shown(stdout, None, None)
    shown(stdout, 3, "three")
"#;

const NESTED_OPTIONAL_LOCALS_PRINTS: &str =
    "False True\nFalse True\nFalse True\nFalse False\nFalse False\nFalse False\n";

/// An optional the checker has seen holds nothing is still an optional where a generic's `T?`
/// makes an optional of it (#2830): `Kept[int?](item=known).item`, with `known` an `int?` given
/// `None` just before, holds that `None` inside, not `None` itself, as one from a lookup always
/// did. So do a parameter narrowed by `is None`, a field narrowed the same way, a `T` worked out
/// from such a name, and a name holding the generic's `int??` given one. Only the word `None` is
/// the outer `None`. Before, each of these was the outer `None`.
#[test]
fn a_none_the_checker_can_see_is_kept_inside_a_generics_optional() -> std::io::Result<()> {
    if !ready() {
        return Ok(());
    }
    prints_in_both_builds("none_seen_inside", NONE_SEEN_INSIDE, NONE_SEEN_INSIDE_PRINTS)
}

const NONE_SEEN_INSIDE: &str = r#"struct Kept[T]:
    item: T?

struct Shelf:
    item: int?

def wrap[T](value: T) -> T?:
    return value

def narrowed(inner: int?) -> str:
    if inner is None:
        return f"{Kept[int?](item=inner).item is None} {wrap(inner) is None}"
    return "held"

def main(stdout: Stdout):
    known: int? = None
    ages = {"a": 1}
    unknown = ages.get("zz")
    stdout.print(Kept[int?](item=known).item is None, Kept[int?](item=unknown).item is None)
    stdout.print(wrap(known) is None, wrap(unknown) is None, wrap(None) is None)
    stdout.print(narrowed(None), narrowed(4))
    shelf = Shelf(item=None)
    if shelf.item is None:
        stdout.print(Kept[int?](item=shelf.item).item is None)
    mut item = Kept[int?](item=5).item
    item = known
    stdout.print(item is None, (item else 7) is None)
    item = None
    stdout.print(item is None)
    stdout.print(Kept[int?](item=known) == Kept[int?](item=unknown), Kept[int?](item=known) == Kept[int?](item=None))
"#;

const NONE_SEEN_INSIDE_PRINTS: &str =
    "False False\nFalse False True\nFalse False held\nFalse\nFalse True\nTrue\nTrue False\n";

/// A function giving back something narrower fits where one giving the wider thing goes, as one
/// giving an `Answer` where `(int) -> Answer?` goes, natively: an arrow written at the call, a
/// function named there, a nested function, either of those kept in a struct's field, and a
/// function taking an `Answer?` where `(Answer) -> int` goes. It wasn't lowered: "it gives
/// (int) -> Answer where (int) -> Answer? goes".
#[test]
fn a_function_giving_something_narrower_fits_where_a_wider_one_goes() -> std::io::Result<()> {
    if !ready() {
        return Ok(());
    }
    prints_in_both_builds(
        "arrow_fitted",
        r#"struct Answer:
    status: int
    body: str

struct Route:
    name: str
    respond: (int) -> Answer?

def first(found: list[int], make: (int) -> Answer?) -> Answer?:
    for number in found:
        answer = make(number)
        if answer is not None:
            return answer
    return None

def plain(number: int) -> Answer:
    return Answer(status=number, body="from a function named where the closure goes")

def loose(answer: Answer?) -> int:
    if answer is None:
        return -1
    return answer.status

def statuses(answers: list[Answer], read: (Answer) -> int) -> list[int]:
    return [read(answer) for answer in answers]

def main(stdout: Stdout):
    offset = 40
    always = first([1, 2], (number) => Answer(status=number + offset, body="made"))
    maybe = first([1, 2], (number) => Answer(status=number, body="even") if number % 2 == 0 else None)
    named = first([3, 4], plain)
    def nested(number: int) -> Answer:
        return Answer(status=number + offset, body="nested")
    kept = first([5, 6], nested)
    route = Route(name="nested", respond=nested)
    other = Route(name="named", respond=plain)
    stdout.print(always, maybe, named, kept)
    respond = route.respond
    again = other.respond
    stdout.print(respond(7), again(8), route.name, other.name)
    stdout.print(statuses([Answer(status=9, body="a")], loose))
    return
"#,
        "Answer(status=41, body=\"made\") Answer(status=2, body=\"even\") Answer(status=3, body=\"from a function named where the closure goes\") Answer(status=45, body=\"nested\")\nAnswer(status=47, body=\"nested\") Answer(status=8, body=\"from a function named where the closure goes\") nested named\n[9]\n",
    )
}

/// An iterator goes where one of wider items goes, natively: a generator function's where an
/// `Iterator[int?]` or an `Iterator[int | str]` goes, a generator expression's, one let go after
/// its first item, and a name declared `Iterator[int?]` and given one, which the checker reads as
/// the `Iterator[int]` it holds. Each item is made to fit as it's asked for. It checked and didn't
/// build: "it gives Iterator[int] where Iterator[int?] goes".
#[test]
fn an_iterator_goes_where_an_iterator_of_wider_items_goes() -> std::io::Result<()> {
    if !ready() {
        return Ok(());
    }
    prints_in_both_builds(
        "iterator_widened",
        ITERATOR_WIDENED,
        "2\n1;2;\n3;6;9;\nlong enough for a block of its own!\n[1, 2]\n",
    )?;
    let counts = counts_of("iterator_widened_counts", ITERATOR_WIDENED)?;
    assert!(counts.ends_with(" live 0"), "{counts}");
    Ok(())
}

const ITERATOR_WIDENED: &str = r#"def numbers() -> Iterator[int]:
    yield 1
    yield 2

def count(items: Iterator[int?]) -> int:
    mut total = 0
    for item in items:
        total += 1
    return total

def show(items: Iterator[int | str]) -> str:
    mut said = ""
    for item in items:
        said += f"{item};"
    return said

def labelled(words: list[str]) -> Iterator[str]:
    for word in words:
        yield word + "!"

def first(items: Iterator[str?]) -> str?:
    for item in items:
        return item
    return None

def main(stdout: Stdout):
    stdout.print(count(numbers()))
    stdout.print(show(numbers()))
    stdout.print(show((n * 3 for n in [1, 2, 3])))
    stdout.print(first(labelled(["long enough for a block of its own", "b"])))
    held: Iterator[int?] = numbers()
    stdout.print(list(held))
"#;

/// A type with an operator for each of several types on its right calls the one for the type
/// that's there, in its own methods, from an extension, and in a function.
#[test]
fn an_operator_is_chosen_by_the_type_on_its_right_natively() -> std::io::Result<()> {
    if !ready() {
        return Ok(());
    }
    let printed = printed_by(
        "operators_by_right",
        "struct Vec2:
    x: float
    y: float

struct Mat2:
    a: float
    b: float
    c: float
    d: float

    def *(self, other: Mat2) -> Mat2:
        return Mat2(
            a=self.a * other.a + self.b * other.c,
            b=self.a * other.b + self.b * other.d,
            c=self.c * other.a + self.d * other.c,
            d=self.c * other.b + self.d * other.d,
        )

extend Mat2:
    def *(self, other: Vec2) -> Vec2:
        return Vec2(x=self.a * other.x + self.b * other.y, y=self.c * other.x + self.d * other.y)

    def *(self, other: float) -> Mat2:
        return Mat2(a=self.a * other, b=self.b * other, c=self.c * other, d=self.d * other)

def main(stdout: Stdout):
    turn = Mat2(a=0.0, b=-1.0, c=1.0, d=0.0)
    twice = turn * turn
    moved = turn * Vec2(x=1.0, y=2.0)
    big = turn * 3.0
    stdout.print(twice.a, twice.d, moved.x, moved.y, big.b)
",
    )?;
    assert_eq!(printed, "-1.0 -1.0 -2.0 1.0 -3.0\n");
    Ok(())
}

/// A type parameter named only in a parameter's type, as `E` is in `make: () -> T fails E`: a
/// generic source written in where it's used doesn't know it, and a call to a generic function
/// learns it from the function it's given.
#[test]
fn a_type_parameter_only_in_a_function_parameter_builds_natively() -> std::io::Result<()> {
    if !ready() {
        return Ok(());
    }
    assert_eq!(
        printed_by(
            "source_with_e",
            r#"error Nope:
    why: str

struct Held[T]:
    value: T

def holding[T, E](make: () -> T fails E) -> with Held[T] fails Nope:
    value = make() except why:
        fail Nope(why="no")
    lend Held[T](value=value) except:
        pass

def one() -> int fails Nope:
    return 1

def main(stdout: Stdout) fails Nope:
    with holding(one)? as held:
        stdout.print(held.value)
"#
        )?,
        "1\n"
    );
    assert_eq!(
        printed_by(
            "call_with_e",
            r#"from std.concurrent import Crashed

error Nope:
    why: str

def started[T, E](make: () -> T fails E) fails Crashed:
    with launch(() => ran(make))?:
        pass

def ran[T, E](make: () -> T fails E):
    _ = make() except E():
        return

def one() -> int fails Nope:
    return 1

def main(stdout: Stdout) fails Crashed:
    started(one)?
    stdout.print("ok")
"#
        )?,
        "ok\n"
    );
    Ok(())
}

/// A string grown in a field, `kept.name += "!"`, of a struct held as a block, as one holding
/// itself is, makes the struct alone first, so a copy taken before keeps the name it had (#273).
#[test]
fn growing_a_field_of_a_block_doesnt_show_through_a_copy() -> std::io::Result<()> {
    if !ready() {
        return Ok(());
    }
    same_as_pinned(
        "grown_field",
        r#"struct Node:
    name: str
    items: list[int]
    next: Node?

def main(stdout: Stdout):
    number = 7
    mut kept = Node(
        name=f"a name long enough to be held in a block of its own, {number}",
        items=[1],
        next=None,
    )
    copied = kept
    kept.name += "!"
    stdout.print(kept.name)
    stdout.print(copied.name)
    mut again = kept
    seen = again
    again.items.append(2)
    stdout.print(again.items, seen.items)
"#,
    )
}

/// A function named in a tuple, as in `(add, 4)`, is held as its closure: unpacked, kept in a
/// name and unpacked later, and called. It once wasn't lowered, as "it gives (int) -> int where
/// function goes".
#[test]
fn functions_named_in_tuples_match_what_was_pinned() -> std::io::Result<()> {
    if !ready() {
        return Ok(());
    }
    same_as_expected_in_both_builds(
        "functions_in_tuples",
        "def add(x: int) -> int:
    return x + 1

def twice(x: int) -> int:
    return x * 2

def main(stdout: Stdout):
    (g, n) = (add, 4)
    stdout.print(g(n))
    pair = (twice, 5)
    (h, m) = pair
    stdout.print(h(m), g(h(1)))
",
    )
}

/// A field changed in place, by a builtin, a method on `ref self` or a `ref` argument, with an
/// argument worked out with a branch, a loop or a call: the field is read once the arguments
/// are, so it has one owner while it changes. Each way gives what was pinned, copies and failures
/// included.
#[test]
fn a_field_changed_with_any_argument_matches_what_was_pinned() -> std::io::Result<()> {
    if !ready() {
        return Ok(());
    }
    same_as_expected_in_both_builds("changed_with_any_argument", CHANGED_WITH_ANY_ARGUMENT)
}

const CHANGED_WITH_ANY_ARGUMENT: &str = r#"struct Bag:
    items = list[int]()

    def add(ref self, value: int):
        self.items.append(value)

def push(ref items: list[int], value: int):
    items.append(value)

def twice(x: int) -> int:
    return x * 2

struct Holder:
    bag = Bag()
    items = list[int]()
    counts = dict[int, int]()
    text = ""

    def put(ref self, value: int, flag: bool):
        self.items.append(1 if flag else 0)
        self.items.append(sum([value for _ in range(2)]))
        self.items.append(len(self.items) if flag else twice(value))
        self.bag.add(value if flag else -value)
        push(ref self.items, value * 3 if value > 1 else 7)
        self.items.extend([value for _ in range(1) if flag])
        self.counts[value % 5] = 1 if flag else 0
        self.text += "a" if flag else "b"

def main(stdout: Stdout):
    mut holder = Holder()
    for i in range(6):
        holder.put(i, i % 2 == 0)
    copy = holder
    holder.put(9, flag=True)
    stdout.print(holder.items, holder.bag.items, holder.counts, holder.text)
    stdout.print(copy.items, copy.bag.items, copy.text)
    zero = len(holder.items) - len(holder.items)
    holder.items.append(10 // zero if zero > 0 else 3)
    stdout.print(len(holder.items))
    holder.items.append(10 // zero)
    stdout.print(len(holder.items))
"#;

/// The same changes, each in a loop: none of them copies the field, whatever its argument is.
#[test]
fn a_field_changed_with_any_argument_is_never_copied() -> std::io::Result<()> {
    if !ready() {
        return Ok(());
    }
    let shapes = [
        "self.items.append(1 if flag else 0)",
        "self.items.append(sum([value for _ in range(2)]))",
        "self.bag.add(value if flag else -value)",
        "push(ref self.items, value * 3 if value > 1 else 7)",
        "self.items.extend([value for _ in range(1) if flag])",
    ];
    for shape in shapes {
        let source = format!(
            "struct Bag:\n    items = list[int]()\n\n    def add(ref self, value: int):\n        self.items.append(value)\n\ndef push(ref items: list[int], value: int):\n    items.append(value)\n\nstruct Holder:\n    bag = Bag()\n    items = list[int]()\n\n    def put(ref self, value: int, flag: bool):\n        {shape}\n\n    def size(self) -> int:\n        return len(self.items) + len(self.bag.items)\n\ndef main(stdout: Stdout):\n    mut holder = Holder()\n    for i in range(2000):\n        holder.put(i, i % 2 == 0)\n    stdout.print(holder.size())\n"
        );
        let counts = counts_of("changed_field", &source)?;
        assert_eq!(count(&counts, "copies"), Some(0), "{shape}: {counts}");
    }
    Ok(())
}

/// A generic struct is shown by the name it's written with, never with its type arguments:
/// `Holder(item=3)`, not `Holder[int](item=3)`. One held in place took its layout's name, which
/// has the arguments, while one in a block, or inside a list or a dict, was shown without. Here
/// it holds an int, a string, a float, another generic struct and an array, alone and inside a
/// list, a dict, a tuple and an optional, through `print`, an f-string and `str()`.
#[test]
fn a_generic_struct_is_shown_without_its_type_arguments() -> std::io::Result<()> {
    if !ready() {
        return Ok(());
    }
    prints_in_both_builds("generic_shown", GENERIC_SHOWN, GENERIC_SHOWN_PRINTS)
}

const GENERIC_SHOWN: &str = r#"struct Holder[T]:
    item: T

struct Pair[A, B]:
    left: A
    right: B

def main(stdout: Stdout):
    stdout.print(Holder(item=3))
    stdout.print(Holder(item="x"))
    stdout.print(Holder(item=2.5))
    stdout.print([Holder(item=1)])
    stdout.print(Holder(item=Holder(item=4)))
    stdout.print(Pair(left=1, right="one"))
    stdout.print({"a": Holder(item=1)}, (Holder(item=1), 2))
    maybe: Holder[int]? = Holder(item=9)
    stdout.print(maybe)
    number = Holder(item=3)
    text = Holder(item="x")
    stdout.print(f"{number} {text}", str(number), str(Holder(item=2.5)), str(text))
    grid: array[int, 2] = [1, 2]
    stdout.print(grid, [grid], Holder(item=grid))
    return
"#;

const GENERIC_SHOWN_PRINTS: &str = r#"Holder(item=3)
Holder(item="x")
Holder(item=2.5)
[Holder(item=1)]
Holder(item=Holder(item=4))
Pair(left=1, right="one")
{"a": Holder(item=1)} (Holder(item=1), 2)
Holder(item=9)
Holder(item=3) Holder(item="x") Holder(item=3) Holder(item=2.5) Holder(item="x")
[1, 2] [[1, 2]] Holder(item=[1, 2])
"#;

/// A generic enum is shown the same way, by the name it's written with: `Choice.Picked(value=7)`,
/// never `Choice[int].Picked(value=7)`. Its cases hold an int, a string, a float and another
/// generic enum, one has two type parameters, and one case holds nothing; alone, inside a generic
/// struct, a list, a dict, a tuple and an optional; through `print`, an f-string, `str()` and a
/// failed `assert`.
#[test]
fn a_generic_enum_is_shown_without_its_type_arguments() -> std::io::Result<()> {
    if !ready() {
        return Ok(());
    }
    prints_in_both_builds("generic_enum_shown", GENERIC_ENUM_SHOWN, GENERIC_ENUM_SHOWN_PRINTS)?;
    let dir = folder("generic_enum_assert")?;
    let (program, executable) = (dir.join("generic_enum_assert.fen"), dir.join("generic_enum_assert"));
    std::fs::write(&program, GENERIC_ENUM_ASSERT)?;
    let built = fennec(&["build", &program.to_string_lossy(), "-o", &executable.to_string_lossy()], &dir)?;
    assert!(built.status.success(), "{}", String::from_utf8_lossy(&built.stderr));
    let (printed, said, code) = outcome(&Command::new(&executable).output_within()?);
    std::fs::remove_dir_all(&dir)?;
    assert_eq!((printed.as_str(), code), ("", Some(1)), "{said}");
    assert!(
        said.contains("the left side is Choice.Picked(value=3) and the right side is Choice.Picked(value=4)"),
        "{said}"
    );
    Ok(())
}

const GENERIC_ENUM_SHOWN: &str = r#"enum Choice[T]:
    Picked(value: T)
    Nothing

enum Either[A, B]:
    Left(value: A)
    Right(value: B)

struct Holder[T]:
    item: T

def none_of_ints() -> Choice[int]:
    return .Nothing

def main(stdout: Stdout):
    number = Choice.Picked(value=7)
    text = Choice.Picked(value="fox")
    ratio = Choice.Picked(value=2.5)
    nothing = none_of_ints()
    stdout.print(number, text, ratio, nothing)
    stdout.print(Choice.Picked(value=Choice.Picked(value=4)), Holder(item=Choice.Picked(value=1)))
    left: Either[int, str] = Either[int, str].Left(value=3)
    right: Either[int, str] = Either[int, str].Right(value="a text long enough for a block of its own")
    stdout.print(left, right)
    stdout.print([number, nothing], {"a": number}, (number, 2))
    maybe: Choice[int]? = number
    stdout.print(maybe)
    stdout.print(f"{number} {text} {nothing}", str(number), str(text), str(nothing))
    return
"#;

const GENERIC_ENUM_SHOWN_PRINTS: &str = r#"Choice.Picked(value=7) Choice.Picked(value="fox") Choice.Picked(value=2.5) Choice.Nothing
Choice.Picked(value=Choice.Picked(value=4)) Holder(item=Choice.Picked(value=1))
Either.Left(value=3) Either.Right(value="a text long enough for a block of its own")
[Choice.Picked(value=7), Choice.Nothing] {"a": Choice.Picked(value=7)} (Choice.Picked(value=7), 2)
Choice.Picked(value=7)
Choice.Picked(value=7) Choice.Picked(value="fox") Choice.Nothing Choice.Picked(value=7) Choice.Picked(value="fox") Choice.Nothing
"#;

const GENERIC_ENUM_ASSERT: &str = r#"enum Choice[T]:
    Picked(value: T)
    Nothing

def main(stdout: Stdout, args: Args):
    # No arguments are given, so this is 0, but the compiler can't know it.
    shift = len(args)
    assert Choice.Picked(value=3 + shift) == Choice.Picked(value=4)
    stdout.print("not reached")
    return
"#;

/// A union with a function member, as a server's `Router | (Request) -> Response`: a struct, an
/// arrow, a named function and an arrow given to a name of the union's type each go in, and the
/// function is called once `case _:` or `is` leaves only it.
#[test]
fn a_union_with_a_function_member_calls_it_once_narrowed_natively() -> std::io::Result<()> {
    if !ready() {
        return Ok(());
    }
    prints_in_both_builds(
        "union_function",
        r#"struct Table:
    rows: int

type Answerer = Table | (int) -> str

def twice(number: int) -> str:
    return str(number * 2)

def use(answer: Answerer) -> str:
    match answer:
        case Table(rows):
            return str(rows)
        case _:
            return answer(3)

def also(answer: Answerer) -> str:
    if answer is Table:
        return f"table {answer.rows}"
    return answer(5)

def main(stdout: Stdout):
    stdout.print(use(Table(rows=2)))
    stdout.print(use((number) => str(number * 2)))
    stdout.print(use(twice))
    held: Answerer = (number) => f"held {number}"
    stdout.print(also(held), also(Table(rows=7)))
    return
"#,
        "2\n6\n6\nheld 5 table 7\n",
    )
}

/// A function where a function type giving back something wider is written, held in a name of
/// that type: an arrow giving back `str` where `(int) -> str?` and `(int) -> str | int` go, a named
/// function where `(int) -> str | int` goes, an arrow giving back `None` given to a `mut` name of
/// it later, and one where `(int) -> str | (str) -> str` goes, which gives back `str` or a function.
/// Each is held as the type written, and reads and calls as that.
#[test]
fn a_function_held_where_a_wider_function_type_is_written_calls_as_that_natively() -> std::io::Result<()> {
    if !ready() {
        return Ok(());
    }
    prints_in_both_builds(
        "wider_function_held",
        r#"type Two = (int) -> str | (str) -> str

def twice(number: int) -> str:
    return f"{number}{number}"

def keep(answer: Two) -> Two:
    return answer

def main(stdout: Stdout):
    maybe: (int) -> str? = (number) => f"maybe {number}"
    either: (int) -> str | int = (number) => f"either {number}"
    named: (int) -> str | int = twice
    mut later: (int) -> str? = twice
    stdout.print(maybe(1) else "none", either(2), named(3), later(4) else "none")
    later = (number) => None
    stdout.print(later(5) else "none")
    held = keep((number) => f"held {number}")
    given = held(6)
    if given is str:
        stdout.print(given)
    return
"#,
        "maybe 1 either 2 33 44\nnone\nheld 6\n",
    )
}

/// What's left of a three-member union after `if store is Lite: return` is the other two, read
/// natively as the union it was: its members told apart with `is` and `match`, each one's
/// fields read once it's narrowed to it, a method all of them have called on it, and it given
/// where a `Pg | Mem` goes, and that where the whole union goes.
#[test]
fn what_is_left_of_a_union_after_is_builds_natively() -> std::io::Result<()> {
    if !ready() {
        return Ok(());
    }
    prints_in_both_builds(
        "union_rest",
        r#"struct Lite:
    name: str

    def label(self) -> str:
        return f"lite {self.name}"

struct Pg:
    host: str

    def label(self) -> str:
        return f"pg {self.host}"

struct Mem:
    size: int

    def label(self) -> str:
        return f"mem {self.size}"

type Three = Lite | Pg | Mem

def which(store: Three) -> str:
    if store is Lite:
        return "lite"
    if store is Pg:
        return f"pg {store.host}"
    return f"mem {store.size}"

def kind(store: Three) -> str:
    if store is Mem:
        return "mem"
    stdout_text = f"{store}"
    match store:
        case Lite(name=_):
            return f"lite {store.name} {stdout_text}"
        case Pg(host=_):
            return f"pg {store.host} {stdout_text}"

def label(store: Three) -> str:
    if store is Lite:
        return "skip"
    return store.label()

def two(store: Pg | Mem) -> str:
    if store is Pg:
        return store.host
    return which(store)

def passed(store: Three) -> str:
    if store is Lite:
        return "lite"
    return two(store)

def main(stdout: Stdout):
    stdout.print(which(Lite(name="a")), which(Pg(host="b")), which(Mem(size=1)))
    stdout.print(kind(Lite(name="a")), kind(Pg(host="b")), kind(Mem(size=1)))
    stdout.print(label(Lite(name="a")), label(Pg(host="b")), label(Mem(size=1)))
    stdout.print(passed(Lite(name="a")), passed(Pg(host="b")), passed(Mem(size=1)))
"#,
        "lite pg b mem 1\nlite a Lite(name=\"a\") pg b Pg(host=\"b\") mem\nskip pg b mem 1\nlite b mem 1\n",
    )
}

/// A union with a generic struct among its members, `str | Secret[str]` or `Box[int] | int`,
/// is held natively: passed in, told apart with `is`, and read as the member it holds.
#[test]
fn a_union_with_a_generic_struct_member_is_held_natively() -> std::io::Result<()> {
    if !ready() {
        return Ok(());
    }
    prints_in_both_builds(
        "union_generic_member",
        r#"from std.crypto import Secret

struct Box[T]:
    value: T

def text_of(given: str | Secret[str]) -> (str, bool):
    if given is str:
        return (given, False)
    return (given.expose_secret(), True)

def size(held: Box[int] | int) -> int:
    if held is int:
        return held
    return held.value * 10

def main(stdout: Stdout):
    stdout.print(text_of("plain"), text_of(Secret.of("hidden"))[1])
    both: list[Box[int] | int] = [Box(value=4), 2]
    stdout.print(size(both[0]), size(both[1]))
"#,
        "(\"plain\", False) True\n40 2\n",
    )
}

/// A program's own type named as a std module is, `path`, with methods of its own, leaves std.path
/// its functions: `Path.inside` still refuses `NUL`. Before, the program's type took every std
/// function whose key started `path.`, as a std type's methods are, and std's code didn't build.
#[test]
fn a_programs_type_named_like_a_std_module_leaves_it_its_functions() -> std::io::Result<()> {
    if !ready() {
        return Ok(());
    }
    let printed = printed_by(
        "type_named_path",
        "from std.path import Path\n\nstruct path:\n    name: str\n\n    def shown(self) -> str:\n        return self.name\n\n\
         def main(stdout: Stdout):\n    stdout.print(path(name=\"p\").shown())\n    \
         safe = Path(\"uploads\").inside(\"NUL\") except why:\n        stdout.print(f\"refused: {why}\")\n        return\n    \
         stdout.print(\"accepted\", safe)\n",
    )?;
    assert_eq!(printed, "p\nrefused: `NUL` can't be a path inside `uploads`\n");
    Ok(())
}

/// Enums held in blocks, as one holding itself is, compare by case first, with no call for another
/// case, and the same case compares its fields: a string, a list, a float, itself and none. `!=`
/// is the opposite, a value is equal to itself, and a module constant compares as one made here.
#[test]
fn enums_in_blocks_compare_by_case_then_fields() -> std::io::Result<()> {
    if !ready() {
        return Ok(());
    }
    prints_in_both_builds(
        "boxed_enum_equal",
        include_str!("../fixtures/boxed_enum_equal.fen"),
        "False True False True False False False True\nTrue False False True False False False True\n\
         False False True True False False False True\nFalse False False False False False False True\n\
         False False False True True False False True\nFalse False False True False True False True\n\
         False False False True False False True True\nTrue True True\n",
    )
}

#[test]
fn tuples_and_structs_compare_as_pinned() -> std::io::Result<()> {
    if !ready() {
        return Ok(());
    }
    same_as_pinned(
        "compare",
        r#"struct Point:
    x: int
    y: float
    name: str

def main(stdout: Stdout):
    a = (1, "b")
    b = (1, "c")
    c = (0, "z")
    stdout.print(a < b, b < a, c < a, a <= a, a == (1, "b"), a != b, (2, 1.5) > (2, 1.25))
    p = Point(x=1, y=2.0, name="fox")
    q = Point(x=1, y=2.0, name="fox")
    stdout.print(p == q, p != Point(x=1, y=2.5, name="fox"))
    mut items = [(3, "c"), (1, "z"), (1, "a"), (2, "b")]
    mut best = items[0]
    for item in items:
        if item < best:
            best = item
    first, second = best
    stdout.print(first, second)
"#,
    )
}

/// A tuple's part is a place, as a struct's field is: changed by index, through a field, a list's
/// item or another tuple, in a `for ref` over `parallel`, and a part's own list changed, each
/// reaching only its own copy. A comprehension goes where a list of optionals goes too. Each
/// was a program that checked and didn't build: "it changes an item of something that has none",
/// and "it gives list[list[int]] where list[list[int]?] goes" (#2755).
const TUPLE_PARTS_CHANGED: &str = r#"struct Box:
    pair: (list[int], int)

def shown(rows: list[list[int]?]) -> str:
    return f"{rows}"

def main(stdout: Stdout):
    base = [1, 2, 3]
    mut pair = (base, 1)
    pair[0][0] = 9
    pair[1] = 5
    pair[0].append(4)
    stdout.print(pair, base)
    mut deep = ((base, 2), 3)
    deep[0][0][1] = 8
    deep[0][1] += 1
    stdout.print(deep, base)
    mut box = Box(pair=(base, 1))
    box.pair[0][2] = 7
    box.pair[1] = 6
    stdout.print(box.pair, base)
    mut rows = [(base, at) for at in range(2)]
    rows[1][0][0] = 9
    rows[0][1] = 4
    stdout.print(rows, base)
    mut named = (base, "a string long enough to need a block of its own")
    named[1] = "short"
    named[0][0] = 3
    stdout.print(named, base)
    mut pairs = [(base, at) for at in range(3)]
    for ref each in parallel(pairs):
        each[0][0] = 6
        each[1] += 10
    stdout.print(pairs, base)
    stdout.print(shown([base for at in range(2)]), base)
"#;

#[test]
fn a_tuple_s_part_changes_in_place_as_a_field_does() -> std::io::Result<()> {
    if !ready() {
        return Ok(());
    }
    prints_built_checking_proofs_too(
        "tuple_parts",
        TUPLE_PARTS_CHANGED,
        r#"([9, 2, 3, 4], 5) [1, 2, 3]
(([1, 8, 3], 3), 3) [1, 2, 3]
([1, 2, 7], 6) [1, 2, 3]
[([1, 2, 3], 4), ([9, 2, 3], 1)] [1, 2, 3]
([3, 2, 3], "short") [1, 2, 3]
[([6, 2, 3], 10), ([6, 2, 3], 11), ([6, 2, 3], 12)] [1, 2, 3]
[[1, 2, 3], [1, 2, 3]] [1, 2, 3]
"#,
    )
}

/// A tuple indexed by a value, its items all one type or joining to one: ints, texts with one long
/// enough to need a block of its own, from each end, and an int beside `None`. It checked and didn't
/// build: the compiler couldn't index a tuple by a value (#2988). It prints what the
/// reference evaluator prints, in a dev build, a release one and one checking proofs, with nothing
/// left; and one past the end stops the program as a list's does, as the evaluator's does.
#[test]
fn a_tuple_indexed_by_a_value_gives_the_item_there() -> std::io::Result<()> {
    if !ready() {
        return Ok(());
    }
    let (name, source) = ("tuple_indexed_by_a_value", TUPLE_INDEXED_BY_A_VALUE);
    let wanted = "4\n3\nash\na text long enough to need a block of its own\nvex\nash\n\
                  a text long enough to need a block of its own\nvex\n1\nNone\n45\n";
    prints_built_checking_proofs_too(name, source, wanted)?;
    assert!(counts_of(name, source)?.ends_with(" live 0"), "{name}");
    let dir = folder("tuple_indexed_past_its_end")?;
    let program = dir.join("past.fen");
    std::fs::write(&program, format!("{TUPLE_INDEXED_BY_A_VALUE}    stdout.print(words[at + 3])\n"))?;
    let (program, output) = (program.to_string_lossy().into_owned(), dir.join("past"));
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
        assert_eq!(String::from_utf8_lossy(&ran.stdout), wanted, "{how:?}: {err}");
        assert!(!ran.status.success(), "{how:?}");
        assert!(err.starts_with("error: index 3 is out of range for length 3\n"), "{how:?}: {err}");
    }
    std::fs::remove_dir_all(&dir)
}

const TUPLE_INDEXED_BY_A_VALUE: &str = r#"def main(stdout: Stdout):
    pair = (3, 4)
    mut at = 1
    stdout.print(pair[at])
    at -= 1
    stdout.print(pair[at])
    words = ("ash", "a text long enough to need a block of its own", "vex")
    for place in range(-3, 3):
        stdout.print(words[place])
    maybe = (1, None)
    for place in range(2):
        stdout.print(maybe[place])
    stdout.print(len(words[at + 1]))
"#;

/// A collection given where one of wider items goes: a list of ints where a list of optional ints
/// goes, as a declared name, an argument, a return and a struct's field; a list of lists; a list and
/// a dict of one struct where a union of two goes; a list of structs where optional ones go; and a
/// comprehension where a list of optional lists goes. Each is remade, each item made to fit, so
/// changing it leaves the first as it was. Each checked and didn't build: "it gives list[int] where
/// list[int?] goes" (#2755, #2833). It prints what the reference evaluator prints, in a dev build,
/// a release one and one checking proofs, with nothing left.
#[test]
fn a_collection_goes_where_one_of_wider_items_goes() -> std::io::Result<()> {
    if !ready() {
        return Ok(());
    }
    let (name, source) =
        ("widened_collections", include_str!("../fixtures/changed_after/widened_collections.fen"));
    prints_built_checking_proofs_too(
        name,
        source,
        include_str!("../fixtures/changed_after/widened_collections.out"),
    )?;
    assert!(counts_of(name, source)?.ends_with(" live 0"), "{name}");
    Ok(())
}

/// A set given where a set of wider items goes, as a `set[int]` where `set[int | str]` goes: as an
/// argument, a declared name and a return. It's remade, each item made to fit, in the order they
/// went in, so changing the new one leaves the first as it was. It checked and didn't build: "it
/// gives set[int] where set[int | str] goes" (#3111). Built checking proofs too, with nothing left.
#[test]
fn a_set_goes_where_a_set_of_wider_items_goes() -> std::io::Result<()> {
    if !ready() {
        return Ok(());
    }
    let source = r#"def members(seen: set[int | str]) -> int:
    return len(seen)

def widened(numbers: set[int]) -> set[int | str]:
    return numbers

def main(stdout: Stdout):
    stdout.print(members({1, 2, 3}))
    numbers = {3, 1, 2}
    mut wide: set[int | str] = numbers
    wide.add("four")
    stdout.print(wide, numbers, 2 in wide, "2" in wide)
    stdout.print(widened({5}))
"#;
    prints_built_checking_proofs_too(
        "widened_set",
        source,
        "3\n{3, 1, 2, \"four\"} {3, 1, 2} True False\n{5}\n",
    )?;
    assert!(counts_of("widened_set", source)?.ends_with(" live 0"));
    Ok(())
}

/// An array given where an array of wider items of its size goes, as an `array[int, 3]` where
/// `array[int?, 3]` goes: as an argument and a declared name, and an array of strings where one
/// of optional strings goes. It's remade, each item made to fit, so changing the new one leaves
/// the first as it was. It checked and didn't build: "it gives array[int, 3] where
/// array[int?, 3] goes". Built checking proofs too, with nothing left.
#[test]
fn an_array_goes_where_an_array_of_wider_items_goes() -> std::io::Result<()> {
    if !ready() {
        return Ok(());
    }
    let source = r#"def doubled(items: array[int?, 3]) -> list[int]:
    return [(item else 0) * 2 for item in items]

def main(stdout: Stdout):
    mut trio = array[int, 3]()
    trio[0] = 4
    trio[2] = 6
    stdout.print(doubled(trio))
    mut maybe: array[int?, 3] = trio
    maybe[1] = None
    stdout.print(maybe[0], maybe[1], maybe[2], trio[1])
    mut words = array[str, 2]()
    words[1] = "a word long enough to be held in a block of its own"
    shown: array[str?, 2] = words
    stdout.print(shown[0] == "", shown[1], len(shown))
"#;
    prints_built_checking_proofs_too(
        "widened_array",
        source,
        "[8, 0, 12]\n4 None 6 0\nTrue a word long enough to be held in a block of its own 2\n",
    )?;
    assert!(counts_of("widened_array", source)?.ends_with(" live 0"));
    Ok(())
}

/// `array[T, N]()` fills an array of sized numbers with their zero, as it does for `int` and
/// `float`: an `f32` Mat4 is `array[f32, 16]()`, and changing an item leaves the rest 0. The
/// checker refused it, saying "an f32 has no zero to fill an array with".
#[test]
fn an_array_of_sized_numbers_is_filled_with_zeros() -> std::io::Result<()> {
    if !ready() {
        return Ok(());
    }
    let source = r"def identity() -> array[f32, 16]:
    mut matrix = array[f32, 16]()
    for at in range(4):
        matrix[at * 5] = f32(1.0)
    return matrix

def main(stdout: Stdout):
    matrix = identity()
    stdout.print(matrix[0], matrix[1], matrix[5], matrix[14], matrix[15], len(matrix))
    mut small = array[u8, 3]()
    small[1] = u8(200)
    stdout.print(small, array[i8, 2](), array[i16, 2](), array[u64, 2]())
";
    prints_in_both_builds(
        "sized_array_zeros",
        source,
        "1.0 0.0 1.0 0.0 1.0 16\n[0, 200, 0] [0, 0] [0, 0] [0, 0]\n",
    )
}

/// The same for every other way a walked item's parts are read: comprehensions and `sum` over a
/// dict's keys, values and items, a `for` that takes each tuple apart, `enumerate`, `zip`, a
/// generator that yields them, `parallel`, and a `Table`'s items and values. Before the fix a
/// comprehension or a `sum` over `values()`, `for left, right in by_int.values()` and
/// `for number, name in by_pair.keys()` each read the entry's key and value, and a `Table`'s
/// `values()` read its id's words.
#[test]
fn a_walked_tuples_parts_are_its_own_however_the_walk_is_written() -> std::io::Result<()> {
    if !ready() || !crate::executables::threads_runtime_built() {
        return Ok(());
    }
    prints_in_both_builds("walked_tuples_every_way", WALKED_EVERY_WAY, WALKED_EVERY_WAY_PRINTS)?;
    assert!(counts_of("walked_tuples_every_way_counts", WALKED_EVERY_WAY)?.ends_with(" live 0"));
    Ok(())
}

const WALKED_EVERY_WAY: &str = r#"# Every other way a walked item's parts are read: comprehensions and `sum` over a dict's keys,
# values and items, `enumerate`, `zip`, a `for` that takes each tuple apart, a generator that
# yields them, `parallel`, and a `Table`'s items. Each key and value is a tuple, so a part read
# from the wrong place shows.

from std.collections import Table

def pair(at: int) -> (int, str):
    return (at, f"key number {at}, long enough for a block")

def each_value(by_int: dict[int, (int, int)]) -> Iterator[(int, int)]:
    for value in by_int.values():
        yield value

def each_key(by_pair: dict[(int, str), (int, int)]) -> Iterator[(int, str)]:
    for key in by_pair.keys():
        yield key

def each_item(by_pair: dict[(int, str), (int, int)]) -> Iterator[((int, str), (int, int))]:
    for item in by_pair.items():
        yield item

def spread(value: (int, int)) -> int:
    return value[1] - value[0]

def main(stdout: Stdout):
    mut by_int: dict[int, (int, int)] = {}
    by_int[1] = (30, 40)
    by_int[2] = (50, 65)
    mut by_pair: dict[(int, str), (int, int)] = {}
    by_pair[pair(3)] = (5, 6)
    by_pair[pair(4)] = (7, 9)
    # Comprehensions and `sum`.
    stdout.print([value[0] for value in by_int.values()], [value[1] for value in by_int.values()])
    stdout.print([key[0] for key in by_pair.keys()], [len(key[1]) for key in by_pair.keys()])
    stdout.print([key[0] * 100 + value[1] for key, value in by_pair.items()])
    stdout.print([item[0][0] * 100 + item[1][0] for item in by_pair.items()])
    stdout.print(sum(value[0] for value in by_int.values()), sum(value[1] for value in by_int.values()))
    stdout.print(sum(key[0] for key in by_pair.keys()), sum(value[1] for key, value in by_pair.items()))
    # A `for` that takes each tuple apart.
    mut lefts = 0
    mut rights = 0
    for left, right in by_int.values():
        lefts += left
        rights += right
    mut numbers = 0
    mut sizes = 0
    for number, name in by_pair.keys():
        numbers += number
        sizes += len(name)
    stdout.print(lefts, rights, numbers, sizes)
    # `enumerate` and `zip` over lists of tuples.
    tuples = [(10, 11), (20, 22)]
    names = [pair(5), pair(6)]
    mut counted = 0
    for at, value in enumerate(tuples):
        counted += at * 1000 + value[0] * 10 + value[1]
    mut numbered = 0
    for numbered_pair in enumerate(tuples):
        numbered += numbered_pair[0] * 1000 + numbered_pair[1][0] * 10 + numbered_pair[1][1]
    mut zipped = 0
    for value, name in zip(tuples, names):
        zipped += value[0] * 10 + value[1] + name[0] * 1000 + len(name[1])
    mut whole = 0
    for both in zip(tuples, names):
        whole += both[0][0] * 10 + both[0][1] + both[1][0] * 1000 + len(both[1][1])
    stdout.print(counted, numbered, zipped, whole)
    # A generator that yields them.
    stdout.print([value[0] for value in each_value(by_int)], [value[1] for value in each_value(by_int)])
    stdout.print([key[0] for key in each_key(by_pair)], [len(key[1]) for key in each_key(by_pair)])
    stdout.print([item[0][0] * 100 + item[1][1] for item in each_item(by_pair)])
    # `parallel`, over a dict's values and over a list of tuples.
    stdout.print([spread(value) for value in parallel(by_int.values())])
    stdout.print([value[0] + value[1] for value in parallel(tuples)])
    # A `Table`'s items and values.
    mut table = Table[(int, str)]()
    _ = table.add(pair(1))
    _ = table.add(pair(2))
    stdout.print([value[0] for value in table.values()], [len(value[1]) for value in table.values()])
    stdout.print([value[0] for id, value in table.items()], sum(len(value[1]) for id, value in table.items()))
    return
"#;

const WALKED_EVERY_WAY_PRINTS: &str = r"[30, 50] [40, 65]
[3, 4] [37, 37]
[306, 409]
[305, 407]
80 105
7 15
80 105 7 74
1333 1333 11407 11407
[30, 50] [40, 65]
[3, 4] [37, 37]
[306, 409]
[10, 15]
[21, 42]
[1, 2] [37, 37]
[1, 2] 74
";

/// What's known to have one owner stops being known where something might give it another: a
/// method keeping a field, a function handing one back, a copy of an item, an item stored
/// twice, a new index, a loop keeping what it changes, and items moving along a list. Each
/// change after has to copy.
#[test]
fn a_field_something_keeps_is_checked_again() -> std::io::Result<()> {
    if !ready() {
        return Ok(());
    }
    let source = r"struct Packet:
    a2: list[int]
    link: int

struct Box:
    items: list[int]
    saved: list[int]
    packets: list[Packet]

    def keep(ref self):
        self.saved = self.items

    def poke(ref self):
        self.items[0] = 1
        self.keep()
        self.items[0] = 99

    def touch(ref self, at: int):
        self.packets[at].a2[0] = 5
        self.packets[at].link = 6

def handed_back(b: Box) -> list[int]:
    return b.items

def main(stdout: Stdout):
    mut b = Box(items=[0, 0], saved=[], packets=[Packet(a2=[0], link=0), Packet(a2=[0], link=0)])
    b.poke()
    stdout.print(b.items, b.saved)
    b.items[1] = 2
    held = handed_back(b)
    b.items[1] = 3
    stdout.print(b.items, held)
    mut at = 0
    b.packets[at].a2[0] = 1
    copied = b.packets[at]
    b.packets[at].a2[0] = 2
    stdout.print(copied.a2, b.packets[0].a2)
    b.packets[1] = b.packets[0]
    at = 1
    b.packets[at].a2[0] = 3
    stdout.print(b.packets[0].a2, b.packets[1].a2)
    mut seen: list[list[int]] = []
    for i in range(3):
        b.items[0] = i
        seen.append(b.items)
    stdout.print(seen)
    b.packets[0] = b.packets[1]
    b.touch(0)
    stdout.print(b.packets[0].a2, b.packets[1].a2, b.packets[0].link, b.packets[1].link)
";
    // Items move along when one before them goes, so the item now at an index is another.
    let shifted = r"struct Packet:
    a2: list[int]
    link: int

def main(stdout: Stdout):
    shared = Packet(a2=[0], link=0)
    mut xs = [Packet(a2=[0], link=0), Packet(a2=[0], link=0), shared]
    mut at = 1
    xs[at].a2[0] = 2
    _ = xs.pop(0)
    xs[at].a2[0] = 3
    stdout.print(shared.a2, xs[0].a2, xs[1].a2)
";
    for (name, how) in [("kept", &[][..]), ("kept_release", &["--release"][..])] {
        let (ours, wanted) = both_built(name, source, how)?;
        assert_eq!(ours, wanted);
        let (ours, wanted) = both_built(&format!("{name}_shifted"), shifted, how)?;
        assert_eq!(ours, wanted);
    }
    Ok(())
}

/// A value a million and three million deep, a chain of structs each in the last one's field, is
/// compared, written as text and copied for a task, on the main thread and in a launched task,
/// with every block freed after. The runtime compared and wrote a value by calling itself for
/// each block it held, so `==` at three million deep and `str` at one million ended the program
/// with a signal and no message, and in a task, on its smaller stack, far sooner. Fable's review of
/// the drop worklist found both.
#[test]
fn a_value_millions_deep_is_compared_written_and_sent() -> std::io::Result<()> {
    if !ready() || !crate::executables::threads_runtime_built() {
        return Ok(());
    }
    let dir = folder("deep_values")?;
    let program = dir.join("deep_values.fen");
    std::fs::copy(Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/deep_values.fen"), &program)?;
    let wanted = "1000000 True False 20888916 True True 1000000\n\
                  in a task: True False 20888916 True True\n\
                  3000000 True False 64888916 True True 3000000\n\
                  in a task: True False 64888916 True True\n";
    // On CI's runner, under the sanitizer, this program took 74 seconds of CPU time by itself,
    // and past 120 among the other tests.
    prints_with_nothing_left_within(&dir, &program, wanted, &["4"], cpu_with_the_sanitizers_cost())
}

/// A program holding enums with strings and lists in every way: each case's blocks are owned by
/// whatever holds the enum.
const ENUMS_HOLDING_BLOCKS: &str = r#"enum Token:
    Blank
    Word(text: str)
    Num(value: int)
    Many(items: list[int], label: str)

enum First:
    Named(name: str)
    Count(value: int)

struct Holder:
    token: Token
    tag: str
    size: int

struct Person:
    name: str
    age: int

enum Wrap:
    Empty
    Who(person: Person)
    Inner(token: Token)

def word(text: str) -> Token:
    return .Word(text)

def describe(token: Token) -> str:
    match token:
        case .Blank:
            return "blank"
        case .Word(text):
            return f"word {text}"
        case .Num(value):
            return f"num {value}"
        case .Many(items, label):
            return f"{label}: {len(items)} items, first {items[0]}"

def replace(ref token: Token, text: str):
    token = .Word(text)

def pick(at: int) -> Token?:
    if at == 0:
        return None
    if at == 1:
        return .Word("a string long enough that it can't be held inline")
    if at == 2:
        return .Word("short")
    return .Many([at], "label")

def someone(at: int) -> Person?:
    if at == 0:
        return None
    return Person("somebody with a name long enough to be a block of its own", at)

def main(stdout: Stdout):
    long = "a string long enough that it can't be held inline"
    tokens = [Token.Blank, word("short"), word(long), Token.Num(7), Token.Many([1, 2, 3], long)]
    for token in tokens:
        stdout.print(describe(token))
        stdout.print(token)
    # Copies, and changes after copying.
    mut a = word(long + "!")
    b = a
    a = .Num(1)
    stdout.print(describe(a), describe(b))
    mut c = b
    replace(ref c, "changed")
    stdout.print(describe(b), describe(c))
    # Reassigning in a loop lets go of what it held.
    mut last = Token.Blank
    for at in range(1000):
        last = word(f"a long string number {at} that doesn't fit inline")
    stdout.print(describe(last))
    # Equality.
    same = [word(long) == word(long), word("x") == word("x"), word("x") == word("y"),
        word("x") != .Num(1), Token.Blank == .Blank, Token.Num(1) == .Num(1),
        Token.Many([1], "a") == .Many([1], "a"), Token.Many([1], "a") == .Many([2], "a"),
        word(long[0:30]) == word(long[0:30])]
    stdout.print(same)
    # In structs and lists.
    held = Holder(word(long), "tag", 3)
    other = held
    stdout.print(describe(held.token), held == other, held.tag)
    stdout.print(held)
    mut list_of = [word("one")]
    for at in range(100):
        list_of.append(word(f"item number {at} long enough not to be held inline"))
    list_of[0] = .Num(9)
    popped = list_of.pop() else return
    stdout.print(len(list_of), describe(list_of[0]), describe(list_of[50]), describe(popped))
    # First case holding a string, moved out and let go of at the end.
    mut first = First.Named(long)
    moved = first
    first = .Named("other")
    stdout.print(first, moved)
    # A struct inside a case, and an enum inside a case.
    wrap = Wrap.Who(Person(long, 3))
    wrapped = [wrap, Wrap.Empty, Wrap.Inner(word(long))]
    for item in wrapped:
        stdout.print(item)
    stdout.print(wrapped[0] == wrap, wrapped[2] == wrap)
    # Optionals of them.
    for at in range(4):
        found = pick(at)
        stdout.print(found)
        if found is not None:
            stdout.print(describe(found))
    mut picked = pick(1)
    for at in range(100):
        picked = pick(at % 4)
    stdout.print(picked)
    who = someone(1)
    stdout.print(who)
"#;

/// The same enums read and written as JSON, and an error with cases as what a failure holds.
const ENUMS_IN_JSON_AND_FAILURES: &str = r#"from std import json


enum Token:
    Blank
    Word(text: str)
    Num(value: int)

error Failure:
    Plain
    Why(reason: str)

enum Shape:
    Empty
    Circle(radius: float)
    Rect(w: float, h: float)

struct Person:
    name: str
    age: int

struct Doc:
    token: Token
    tokens: list[Token]
    name: str

def get(at: int) -> int fails Failure:
    if at == 0:
        fail .Why("a reason long enough to be held as a block of its own")
    if at == 1:
        fail .Plain
    return at

def main(stdout: Stdout):
    long = "a string long enough that it can't be held inline"
    # Failures holding them.
    for at in range(3):
        value = get(at) except failure:
            stdout.print("err", failure)
            continue
        stdout.print("ok", value)
    # JSON of them.
    d = Doc(.Word(long), [Token.Blank, Token.Num(2), Token.Word("x")], long)
    text = json.dumps(d)
    stdout.print(text)
    back = json.loads[Doc](text) except ParseError(): Doc(.Blank, [], "")
    stdout.print(back == d, back)
    token = json.loads[Token](json.dumps(Token.Word(long))) except ParseError(): .Blank
    stdout.print(token)
    tokens = json.loads[list[Token]](json.dumps(d.tokens)) except ParseError(): []
    stdout.print(tokens)
    # An expected value whose error is one.
    stdout.print(get(5).expect("five is fine"))
    # Enums that hold numbers only, printed.
    stdout.print(Shape.Circle(1.5), Shape.Empty, [Shape.Rect(1.0, h=2.0)])
    stdout.print(f"{Shape.Rect(1.0, h=2.0)}")
"#;

/// The shared block behaves as a block of its own would: compared, matched, printed, held in
/// lists and dicts, and made and let go of on other threads.
#[test]
fn cases_with_no_fields_match_what_was_pinned() -> std::io::Result<()> {
    if !ready() {
        return Ok(());
    }
    same_as_pinned("shared_leaves", &format!("{SHARED_LEAVES_TREE}{SHARED_LEAVES_MAIN}"))
}

const SHARED_LEAVES_MAIN: &str = r#"def main(stdout: Stdout):
    mut leaves = [Tree.Leaf, build(1), Tree.Leaf]
    stdout.print(count(build(10)), leaves[0] == leaves[2], leaves[0] == leaves[1], build(2) == build(2))
    stdout.print(build(1), leaves[0])
    mut named = {"leaf": Tree.Leaf, "node": build(1)}
    named["leaf"] = build(2)
    named["other"] = .Leaf
    stdout.print(count(named["leaf"]), count(named["other"]), named["other"] == .Leaf)
    mut trees = [build(n % 4) for n in range(64)]
    for ref tree in parallel(trees):
        tree = .Node(left=tree, right=.Leaf)
    total = sum(count(tree) for tree in trees)
    stdout.print(total)
    leaves = []
    stdout.print(len(leaves), Tree.Leaf == build(0))
"#;

#[test]
fn enums_holding_blocks_match_what_was_pinned() -> std::io::Result<()> {
    if !ready() {
        return Ok(());
    }
    same_as_pinned("enums_holding_blocks", ENUMS_HOLDING_BLOCKS)?;
    same_as_pinned("enums_in_json_and_results", ENUMS_IN_JSON_AND_FAILURES)
}

/// Unions held in place, each with its member's case first: in lists and fields, optional,
/// narrowed by `is`, read through methods every member has, compared, and copied when changed,
/// with members that hold strings and lists.
#[test]
fn unions_holding_blocks_match_what_was_pinned() -> std::io::Result<()> {
    if !ready() {
        return Ok(());
    }
    same_as_expected_in_both_builds("unions_holding_blocks", UNIONS_HOLDING_BLOCKS)
}

/// A member given where a builtin takes its union: a dict's key to `get`, `pop` and `in`, a
/// set's item to `add` and `in`, and a list's item to `append`.
#[test]
fn members_given_to_builtins_taking_a_union_match_what_was_pinned() -> std::io::Result<()> {
    if !ready() {
        return Ok(());
    }
    same_as_expected_in_both_builds("members_given_to_builtins", MEMBERS_GIVEN_TO_BUILTINS)
}

/// A generic enum's cases are made natively: worked out from their arguments, with their types
/// written as `Choice[int].Nothing`, from a function's return type, and in a list, and a `match`
/// reads each case's field as the type it is there.
#[test]
fn a_generic_enums_cases_are_made_and_matched_natively() -> std::io::Result<()> {
    if !ready() {
        return Ok(());
    }
    assert_eq!(
        printed_by(
            "generic_enum_cases",
            r#"enum Choice[T]:
    Picked(value: T)
    Nothing

def make(name: str) -> Choice[str]:
    if name == "": return Choice.Nothing
    return .Picked(value=name)

def shown(choice: Choice[int]) -> str:
    match choice:
        case .Picked(value):
            return f"picked {value + 1}"
        case .Nothing:
            return "nothing"

def main(stdout: Stdout):
    stdout.print(shown(Choice.Picked(value=7)), shown(Choice[int].Nothing))
    stdout.print(make("fox"), make(""))
    numbers = [Choice.Picked(value=1), Choice.Nothing, Choice.Picked(value=3)]
    stdout.print(numbers)
    stdout.print(Choice[float].Nothing, Choice[str].Picked(value="x"))
"#
        )?,
        "picked 8 nothing\nChoice.Picked(value=\"fox\") Choice.Nothing\n\
         [Choice.Picked(value=1), Choice.Nothing, Choice.Picked(value=3)]\nChoice.Nothing Choice.Picked(value=\"x\")\n"
    );
    Ok(())
}

/// A generic type built where one of it is expected takes its types from there: a `Box[int |
/// str]` built from an int or a str, in a parameter, a name's type and a list of them.
#[test]
fn generic_types_built_where_one_is_expected_match_what_was_pinned() -> std::io::Result<()> {
    if !ready() {
        return Ok(());
    }
    same_as_expected_in_both_builds("generics_expected", GENERICS_EXPECTED)
}

/// A generic function whose type parameter is only in an `Iterator[T]` it's given works out
/// what `T` is from the iterator. It once couldn't, so the caller didn't build natively.
#[test]
fn a_generic_over_an_iterator_takes_its_type_from_it() -> std::io::Result<()> {
    if !ready() {
        return Ok(());
    }
    same_as_expected_in_both_builds(
        "generic_iterator",
        r#"def count[T](items: Iterator[T]) -> int:
    mut n = 0
    for _ in items:
        n += 1
    return n

def last_of[T](items: Iterator[T], otherwise: T) -> T:
    mut last = otherwise
    for item in items:
        last = item
    return last

def main(stdout: Stdout):
    stdout.print(count(x * 2 for x in range(10)), count(s for s in ["a", "b"]))
    stdout.print(count(f for f in [1.5, 2.5, 3.5]), last_of((w for w in ["p", "q"]), otherwise="none"))
"#,
    )
}

/// A generic function given only a `None` for its type parameter has its copy made with it
/// standing for nothing, as the checker has it: `same(None)` and `count([None, None])` passed
/// `fennec check` and didn't build, as a `None` never settled a type parameter, since one given
/// where a `T?` goes says nothing of `T` (#2842). That one still says nothing: `or_else(None,
/// otherwise=5)` takes `T` from the `5`.
#[test]
fn a_generic_given_only_none_for_its_type_builds_natively() -> std::io::Result<()> {
    if !ready() {
        return Ok(());
    }
    prints_in_both_builds("generic_given_none", GENERIC_GIVEN_NONE, GENERIC_GIVEN_NONE_PRINTS)
}

const GENERIC_GIVEN_NONE: &str = r#"def same[T](item: T) -> T:
    return item

def kept[T](item: T) -> T?:
    return item

def count[T](items: list[T]) -> int:
    return len(items)

def or_else[T](item: T?, otherwise: T) -> T:
    return item else otherwise

def main(stdout: Stdout):
    held: int? = same(None)
    stdout.print(same(None), held, kept(None) is None, count([None, None]))
    stdout.print(or_else(None, otherwise=5) + 1, or_else(None, otherwise="five"))
"#;

const GENERIC_GIVEN_NONE_PRINTS: &str = "None None True 2\n6 five\n";

const GENERICS_EXPECTED: &str = r#"struct Box[T]:
    value: T

struct Held[T]:
    items: list[Box[T]]
    plain: list[T]

def show(box: Box[int | str]) -> str:
    value = box.value
    if value is int: return f"int {value + 1}"
    return f"str {value}"

def count(held: Held[int | str]) -> str:
    return f"{len(held.items)} {show(held.items[1])} {len(held.plain)}"

def main(stdout: Stdout):
    name = "x"
    stdout.print(show(Box(value=3)), show(Box(value=name)))
    stdout.print(count(Held(items=[Box(value=1), Box(value=name)], plain=[name, 2])))
    kept: Box[int | str] = Box(value=4)
    stdout.print(show(kept))
"#;

const MEMBERS_GIVEN_TO_BUILTINS: &str = r#"struct Circle:
    radius: float

struct Square:
    side: float

type Shape = Circle | Square

def main(stdout: Stdout):
    mut counts: dict[int | str, int] = {1: 2, "fox": 3}
    stdout.print(counts.get("owl") else 0, counts.get("fox") else 0, counts.get(1) else 0)
    key: int | str = "owl"
    stdout.print(counts.get(key) else 7)
    stdout.print("fox" in counts, 5 in counts, "owl" not in counts)
    _ = counts.pop("fox")
    stdout.print(len(counts), counts)
    mut shapes: list[Shape] = []
    shapes.append(Circle(radius=1.0))
    shapes.append(Square(side=2.0))
    stdout.print(len(shapes))
    mut seen: set[int | str] = {1}
    seen.add("a")
    seen.add(2)
    seen.add("a")
    stdout.print(len(seen), "a" in seen, 3 in seen)
"#;

const UNIONS_HOLDING_BLOCKS: &str = r#"struct Circle:
    radius: float

    def area(self) -> float:
        return 3.0 * self.radius * self.radius

    def name(self) -> str:
        return "circle"

struct Square:
    side: float

    def area(self) -> float:
        return self.side * self.side

    def name(self) -> str:
        return "square"

struct Label:
    text: str
    tags: list[str]

    def area(self) -> float:
        return float(len(self.text))

    def name(self) -> str:
        return f"label {self.text}"

type Shape = Circle | Square | Label

struct Holder:
    shape: Shape
    note: int | str

def describe(value: int | str) -> str:
    if value is int: return f"int {value}"
    return f"str {value.upper()}"

def measure(value: float | int) -> str:
    if value is float: return f"float {value}"
    return f"int {value}"

def biggest(shapes: list[Shape]) -> Shape:
    mut best = shapes[0]
    for shape in shapes:
        if shape.area() > best.area():
            best = shape
    return best

def maybe(at: int, shapes: list[Shape]) -> Shape?:
    if at < len(shapes):
        return shapes[at]
    return None

def main(stdout: Stdout):
    mut shapes: list[Shape] = []
    for i in range(1000):
        if i % 3 == 0:
            shapes.append(Circle(radius=float(i % 7)))
        elif i % 3 == 1:
            shapes.append(Square(side=float(i % 5)))
        else:
            shapes.append(Label(text=f"l{i}", tags=["a", f"t{i}"]))
    mut total = 0.0
    mut circles = 0
    mut letters = 0
    for shape in shapes:
        total += shape.area()
        if shape is Circle:
            circles += 1
        if shape is Label:
            letters += len(shape.tags) + len(shape.text)
    stdout.print(total, circles, letters)
    big = biggest(shapes)
    stdout.print(big.name())
    copied = shapes
    mut changed = shapes
    changed[1] = Label(text="swapped", tags=[])
    (was, now) = (copied[1], changed[1])
    stdout.print(was.name(), now.name(), copied[1] == changed[1], copied[0] == changed[0])
    holder = Holder(shape=shapes[2], note="hello")
    other = Holder(shape=Circle(radius=2.0), note=42)
    stdout.print(holder.shape.name(), describe(holder.note), other.shape.area(), describe(other.note))
    stdout.print(measure(1.5), describe(-3), describe("fox"), measure(7))
    found = maybe(5, shapes)
    if found is None:
        stdout.print("none")
    else:
        shape: Shape = found
        stdout.print("found", shape.name())
    stdout.print(maybe(5000, shapes) is None)
    mut notes: list[int | str] = [1, "two", 3]
    notes.append("four")
    mut joined = []
    for note in notes:
        joined.append(describe(note))
    stdout.print(", ".join(joined), notes[1] == "two", notes[0] == 1, notes[0] == "1")
"#;

/// `copy` with fields changes only what it names and runs the `where` rule of each field it
/// changes, so a copy that breaks one stops the program as a write would.
#[test]
fn copy_with_fields_runs_their_rules() -> std::io::Result<()> {
    if !ready() {
        return Ok(());
    }
    same_as_pinned(
        "copy_with_fields",
        r#"struct Player:
    name: str
    level: int where level >= 1

def main(stdout: Stdout):
    player = Player(name="Ash", level=5)
    raised = copy(player, level=player.level + 1)
    stdout.print(player.level, raised.level, raised.name)
    stdout.print(copy(player, name="Kit", level=player.level - 5).level)
"#,
    )
}

/// `list[int]()`, `dict[str, int]()` and `set[str]()` keep what they hold when the program's
/// checked again: once trimmed to build, after a `with` is written in, and as a constant.
#[test]
fn a_typed_empty_collection_keeps_its_type_when_checked_again() -> std::io::Result<()> {
    if !ready() {
        return Ok(());
    }
    let printed = printed_by(
        "typed_empty_list",
        "def main(stdout: Stdout):\n    stdout.print(list[int](), len(list[int]()))\n",
    )?;
    assert_eq!(printed, "[] 0\n");
    let printed = printed_by(
        "typed_empty_in_a_with",
        "def opened() -> with int:\n    lend 1\n\ndef main(stdout: Stdout):\n    with opened() as n:\n        stdout.print(list[int](), n)\n",
    )?;
    assert_eq!(printed, "[] 1\n");
    let printed = printed_by(
        "typed_empties",
        "EMPTY = list[int]()\n\ndef main(stdout: Stdout):\n    mut d = dict[str, int]()\n    d[\"a\"] = 1\n    s = set[str]()\n    stdout.print(EMPTY, d, s, len([1]) > len(list[int]()))\n",
    )?;
    assert_eq!(printed, "[] {\"a\": 1} set() True\n");
    Ok(())
}

/// `None` itself inside a tuple.
#[test]
fn none_in_a_tuple_matches_what_was_pinned() -> std::io::Result<()> {
    if !ready() {
        return Ok(());
    }
    same_as_pinned(
        "none_in_tuple",
        r#"def main(stdout: Stdout):
    pair = (1, None)
    stdout.print(pair, (None, "a"), (None, None))
    stdout.print(pair == (1, None), [(1, None), (2, None)])
"#,
    )
}

/// A `match` case naming a union's member narrows the subject to it, natively: its own fields
/// read there, and its own `with` source runs, for each of three members.
#[test]
fn a_match_case_narrows_its_subject_natively() -> std::io::Result<()> {
    if !ready() {
        return Ok(());
    }
    prints_in_both_builds(
        "match_narrows",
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

struct Mem:
    size: int

    def run(self, text: str) -> int fails Nope:
        return len(text) * 3

    def transaction(self) -> with Transaction fails Nope:
        lend Transaction(log="mem") except:
            pass

type Store = Lite | Postgres | Mem

def saved(store: Store) -> str fails Nope:
    match store:
        case Lite(name=_):
            with store.transaction()? as tx:
                count = store.run("abc")?
                return f"{tx.log} {count} {store.name}"
        case Postgres(host=_):
            with store.transaction()? as tx:
                count = store.run("abc")?
                return f"{tx.log} {count} {store.host}"
        case Mem(size=_):
            with store.transaction()? as tx:
                count = store.run("abc")?
                return f"{tx.log} {count} {store.size}"
    return ""

def main(stdout: Stdout) fails Nope:
    stdout.print(saved(Lite(name="a"))?, saved(Postgres(host="b"))?, saved(Mem(size=4))?)
"#,
        "lite 3 a pg 6 b mem 9 4\n",
    )
}

/// A generic's `T?` with `T` an optional is an optional of it, which keeps a `None` inside apart
/// (#2413): `first` of a `list[str?]` holding `None` found something, and so did a
/// `SortedMap[int, str?]`'s `get` and `remove` of a key whose value is `None`. Pinned when the two
/// were the same, it now pins what decisions.md has: `T??` never collapses into `T?`.
#[test]
fn an_optional_of_an_optional_keeps_its_none_apart_as_pinned() -> std::io::Result<()> {
    if !ready() {
        return Ok(());
    }
    same_as_pinned(
        "optional_of_optional",
        r#"from std.collections import SortedMap

def first[T](items: list[T]) -> T?:
    if len(items) > 0:
        return items[0]
    return None

def words() -> list[str?]:
    return ["kit", None]

def numbers() -> list[int?]:
    return [None, 3]

def main(stdout: Stdout):
    stdout.print(first(words()), first(words()[1:]) is None, first(numbers()) is None)
    mut map = SortedMap[int, str?]()
    map[1] = None
    map[2] = "kit"
    stdout.print(map.get(1) is None, map.get(2), map.get(3) is None)
    stdout.print(map.remove(2), map.remove(1) is None, len(map))
"#,
    )
}

/// `T.make()` calls the function of the type each copy of a generic stands for.
#[test]
fn a_type_parameter_calls_its_types_function() -> std::io::Result<()> {
    if !ready() {
        return Ok(());
    }
    let source = "interface Made:\n    def make() -> Self\n\n\
                  struct Part:\n    x = 1\n\n    def make() -> Self:\n        return Self(x=7)\n\n\
                  struct Other:\n    name = \"\"\n\n    def make() -> Self:\n        return Self(name=\"other\")\n\n\
                  def build[T: Made]() -> T:\n    return T.make()\n\n\
                  def twice[T: Made]() -> list[T]:\n    return [build[T](), T.make()]\n\n\
                  def main(stdout: Stdout):\n    stdout.print(build[Part]().x, build[Other]().name)\n    \
                  made: Part = build()\n    stdout.print(made.x, len(twice[Other]()))\n";
    let dir = folder("type_param_function")?;
    let program = dir.join("made.fen");
    std::fs::write(&program, source)?;
    let (program, executable) = (program.to_string_lossy().into_owned(), dir.join("made"));
    let built = fennec(&["build", &program, "-o", &executable.to_string_lossy()], &dir)?;
    assert!(built.status.success(), "{}", String::from_utf8_lossy(&built.stderr));
    let ours = outcome(&Command::new(&executable).output_within()?);
    std::fs::remove_dir_all(&dir)?;
    assert_eq!(ours.0, "7 other\n7 2\n");
    Ok(())
}

/// What's written where its type is known takes that type: a case with a leading dot after `else`
/// and on either side of a one-line `if`, a number where an optional or a failing sized type goes,
/// and a function and an enum's case a `shared` value holds. Each was refused or stopped the
/// compiler.
#[test]
fn what_is_written_where_its_type_is_known_takes_that_type() -> std::io::Result<()> {
    if !ready() {
        return Ok(());
    }
    prints_holding_nothing(
        "written_where_known",
        include_str!("../fixtures/written_where_its_type_is_known.fen"),
        include_str!("../fixtures/written_where_its_type_is_known.out"),
    )
}

/// A function by name goes wherever any that takes and gives back the same does: in a list, a
/// tuple, a dict and a generic's field that later hold others, in a `mut` name, in one first given
/// `None`, and through a `T` whose value is called at once.
#[test]
fn a_function_by_name_is_held_as_any_like_it_natively() -> std::io::Result<()> {
    if !ready() {
        return Ok(());
    }
    prints_in_both_builds(
        "function_by_name",
        r#"struct Cell[T]:
    held: T

def one() -> int:
    return 1

def two() -> int:
    return 2

def same[T](value: T) -> T:
    return value

def main(stdout: Stdout):
    mut steps = []
    steps.append(one)
    steps.append(two)
    stdout.print([step() for step in steps])
    first, second = (one, two)
    stdout.print(first(), second())
    mut named = {"a": one}
    named["b"] = two
    stdout.print([step() for step in named.values()])
    mut cell = Cell(held=one)
    cell.held = two
    held = cell.held
    stdout.print(held())
    base = 4
    mut turn = one
    stdout.print(turn())
    turn = () => base + 1
    stdout.print(turn())
    mut last = None
    last = two
    if last is not None:
        stdout.print(last())
    def job() -> int:
        return base + 2
    kept = same(job)
    stdout.print(same(job)(), kept(), same(two)())
"#,
        "[1, 2]\n1 2\n[1, 2]\n2\n1\n5\n2\n6 6 2\n",
    )
}

/// A function capturing an optional lets go of what it holds, if it holds anything: a text, a list,
/// a dict, a struct and a function, there and `None`. Letting go of one that captured a `None` read
/// the block at no address, and one that captured a text read its header as a block's.
#[test]
fn a_function_that_captures_an_optional_lets_go_of_it() -> std::io::Result<()> {
    if !ready() {
        return Ok(());
    }
    prints_holding_nothing(
        "captured_optionals",
        r#"struct Row:
    name: str
    marks: list[int]

struct Point:
    x: int
    y: int

struct Held:
    note: str?
    tag: str

def text(n: int) -> str?:
    return f"a text too long to be held inside its header, {n}" if n % 2 == 0 else None

def numbers(n: int) -> list[int]?:
    return [n, n + 1] if n % 2 == 0 else None

def counts(n: int) -> dict[str, int]?:
    return {"a": n} if n % 2 == 0 else None

def row(n: int) -> Row?:
    return Row(name="a name too long to be held inside its header", marks=[n]) if n % 2 == 0 else None

def point(n: int) -> Point?:
    return Point(x=n, y=2) if n % 2 == 0 else None

def held(n: int) -> Held?:
    return Held(note=text(n), tag="t") if n < 3 else None

def told(note: str?) -> () -> str:
    return () => note else "none"

def one() -> int:
    return 1

def main(stdout: Stdout):
    for n in range(4):
        note = text(n)
        some = numbers(n)
        by_name = counts(n)
        found = row(n)
        at = point(n)
        kept = held(n)
        size = () => len(note else "")
        def all() -> int:
            marks = found.marks else list[int]()
            return len(some else list[int]()) + len(by_name else dict[str, int]()) + len(marks)
        def places() -> int:
            tag = kept.tag else ""
            return (at.x else -1) + len(tag)
        stdout.print(size(), all(), places())
    mut jobs = [told(text(0)), told(None), told("short")]
    stdout.print([job() for job in jobs])
    _ = jobs.pop()
    jobs.append(told(text(2)))
    stdout.print([job() for job in jobs])
    mut step = None
    if len(jobs) == 3:
        step = one
    def stepped() -> int:
        return step() if step is not None else 0
    stdout.print(stepped())
"#,
        "47 4 1\n0 0 0\n47 4 3\n0 0 -1\n[\"a text too long to be held inside its header, 0\", \"none\", \"short\"]\n[\"a text too long to be held inside its header, 0\", \"none\", \"a text too long to be held inside its header, 2\"]\n1\n",
    )
}

/// An optional whose `None` is no block crosses a channel, there and `None`: a text, short and
/// long, and a list. One never taken goes with the channel. None of these built.
#[test]
fn an_optional_text_or_list_crosses_a_channel() -> std::io::Result<()> {
    if !ready() {
        return Ok(());
    }
    prints_holding_nothing(
        "sent_optionals",
        r#"from std.concurrent import Channel, Closed, Crashed, Inbox, channel

def told(inbox: Inbox[str?], total: shared list[str]):
    for held in inbox:
        lock total as ref t:
            t.append(held else "none")

def counted(inbox: Inbox[list[str]?], total: shared list[str]):
    for held in inbox:
        lock total as ref t:
            t.append("none" if held is None else str(len(held)))

def main(stdout: Stdout) fails Closed | Crashed:
    shared total = list[str]()
    with launch((inbox) => told(inbox, total))? as box:
        box.send("a text too long to be held in a header itself")?
        box.send(None)?
        box.send("short")?
        box.send("")?
    lock total as t:
        stdout.print(t)
    shared sizes = list[str]()
    with launch((inbox) => counted(inbox, sizes))? as box:
        box.send(["a text too long to be held in a header itself", "b"])?
        box.send(None)?
        box.send([])?
    lock sizes as t:
        stdout.print(t)
    with channel[str?](size=4) as kept:
        kept.send("never taken, and long enough to be in a block")?
        kept.send(None)?
"#,
        "[\"a text too long to be held in a header itself\", \"none\", \"short\", \"\"]\n[\"2\", \"none\", \"0\"]\n",
    )
}

/// A constant can be of any type a local name can: a generic struct or enum, a sized number, one
/// that may be `None`, a list of a union, or an array. A `Box[int]` checked and didn't build.
#[test]
fn a_constant_can_be_of_any_type() -> std::io::Result<()> {
    if !ready() {
        return Ok(());
    }
    prints_in_both_builds(
        "constants_of_any_type",
        r#"struct Box[T]:
    held: T

    def shown(self) -> str:
        return f"<{self.held}>"

enum Tree[T]:
    Leaf
    Node(held: T, below: list[Tree[T]])

A: Box[int] = Box(held=1)
B = Box(held="text that is long enough to be on the heap")
C: Box[u8?] = Box(held=None)
D: Box[int | str] = Box(held="an owned text, " + "long enough for a block")
E: list[Box[u8]] = [Box(held=1), Box(held=255)]
F: dict[str, Box[list[str]]] = {"a": Box(held=["one", "two"])}
G = Box(held=Box(held=[1, 2]))
H: Tree[str] = .Node("top " + "of a tree that's on the heap", [.Leaf, .Node("low", [])])
I: Box[int]? = None
J: (Box[int], str) = (Box(held=2), "two")
K = [Box(held=n) for n in range(3)]
L: Box[f32?] = Box(held=0.5)

LIMIT: u8 = 255
LEVELS: list[u8?] = [1, None]
MIXED: list[int | str] = [1, "a"]
ROOMS: array[int, 2] = [1, 2]
HALF: f32? = 0.5

def pass_on(box: Box[int]) -> int:
    return box.held

def main(stdout: Stdout):
    stdout.print(A, B, C, D, E, F, G, H, I, J, K, L)
    stdout.print(A.shown(), B.shown(), E[1].held, G.held.held[1], J[0].shown(), pass_on(A))
    mut mine = F
    mine["a"].held.append("three")
    stdout.print(mine, F)
    tell = () => D.held
    stdout.print(tell(), [each.held for each in K], L.held else 1.0)
    stdout.print(LIMIT - 1, LEVELS, MIXED, ROOMS[1], HALF else 1.5)
"#,
        r#"Box(held=1) Box(held="text that is long enough to be on the heap") Box(held=None) Box(held="an owned text, long enough for a block") [Box(held=1), Box(held=255)] {"a": Box(held=["one", "two"])} Box(held=Box(held=[1, 2])) Tree.Node(held="top of a tree that's on the heap", below=[Tree.Leaf, Tree.Node(held="low", below=[])]) None (Box(held=2), "two") [Box(held=0), Box(held=1), Box(held=2)] Box(held=0.5)
<1> <text that is long enough to be on the heap> 255 2 <2> 1
{"a": Box(held=["one", "two", "three"])} {"a": Box(held=["one", "two"])}
an owned text, long enough for a block [0, 1, 2] 0.5
254 [1, None] [1, "a"] 2 0.5
"#,
    )
}

/// A function that takes or gives a generic struct is passed, sorted by and kept by its name: it's
/// lowered as a copy, which its name as a value didn't ask for.
#[test]
fn a_function_of_a_generic_struct_is_a_value() -> std::io::Result<()> {
    if !ready() {
        return Ok(());
    }
    prints_holding_nothing(
        "a_function_of_a_generic_struct_is_a_value",
        r#"struct Cell[T]:
    held: T

struct Pair[A, B]:
    left: A
    right: B

def read(cell: Cell[str]) -> str:
    return cell.held

def made(n: int) -> Cell[int]:
    return Cell(held=n)

def turned(pair: Pair[int, str]) -> Pair[str, int]:
    return Pair(left=pair.right, right=pair.left)

def filled(cells: list[Cell[int]?]) -> int:
    return sum([0 if cell is None else cell.held for cell in cells])

def twice[T, U](value: T, change: (T) -> U) -> list[U]:
    return [change(value), change(value)]

def main(stdout: Stdout):
    cells = [Cell(held="b"), Cell(held="a")]
    stdout.print(sorted(cells, key=read), twice(4, made), twice(Pair(left=1, right="one"), turned))
    steps = [turned, turned]
    stdout.print([step(Pair(left=2, right="two")) for step in steps])
    count = filled
    stdout.print(count([Cell(held=3), None, Cell(held=4)]))
"#,
        r#"[Cell(held="a"), Cell(held="b")] [Cell(held=4), Cell(held=4)] [Pair(left="one", right=1), Pair(left="one", right=1)]
[Pair(left="two", right=2), Pair(left="two", right=2)]
7
"#,
    )
}

/// A `case` names a generic struct without its arguments, `Box(one)` for a `Box[str]`, on its own,
/// in an optional and as a member of a union, and what it binds has the type the arguments give.
/// It checked on its own and didn't build, and in a union it was said not to handle `Box[str]`.
#[test]
fn a_case_takes_a_generic_struct_by_its_name() -> std::io::Result<()> {
    if !ready() {
        return Ok(());
    }
    prints_holding_nothing("generic_struct_cases", GENERIC_STRUCT_CASES, GENERIC_STRUCT_CASES_PRINT)
}

const GENERIC_STRUCT_CASES: &str = r#"struct Box[T]:
    one: T

struct Two[A, B]:
    first: A
    second: B

struct Point:
    x: int

enum Pick[T]:
    One(of: T)
    Neither

type Item = Box[str] | Two[int, list[str]] | Point | Pick[int]

def said(it: Item) -> str:
    match it:
        case Box(one) if len(one) > 20: return f"a long box, {it.one}"
        case Box(one): return f"a box of {one}"
        case Two(first=0, second=_): return "two from nothing"
        case Two(first, second): return f"two, {first} and {second}, {len(it.second)}"
        case Point(x): return f"a point at {x + it.x}"
        case _: return f"{it}"

def count(it: Item) -> int:
    return match it:
        case Box(_) | Point(_): 1
        case _: 2

def alone(it: Two[Box[int], str]) -> int:
    match it:
        case Two(Box(3), _): return 0
        case Two(Box(one), second): return one + len(second)
        case _: return -1

def missing(it: (Box[int] | Point)?) -> int:
    match it:
        case None: return 0
        case Box(one): return one
        case Point(x): return -x
        case _: return 9

def held(it: Box[int]?) -> int:
    match it:
        case Box(one): return one + 1
        case _: return 0

def main(stdout: Stdout):
    items: list[Item] = [
        Box("kit"), Box("a text long enough for a block of its own"), Two(0, ["a"]), Two(2, ["b", "c"]), Point(4), Pick.One(5),
    ]
    stdout.print([said(it) for it in items])
    stdout.print([count(it) for it in items])
    stdout.print(alone(Two(Box(3), "a")), alone(Two(Box(4), "ab")))
    stdout.print(missing(None), missing(Box(3)), missing(Point(3)))
    stdout.print(held(None), held(Box(3)))
"#;

const GENERIC_STRUCT_CASES_PRINT: &str = r#"["a box of kit", "a long box, a text long enough for a block of its own", "two from nothing", "two, 2 and [\"b\", \"c\"], 2", "a point at 8", "Pick.One(of=5)"]
[1, 1, 2, 2, 1, 2]
0 6
0 3 -3
0 4
"#;

const PLACES_CHECKED: &str = r#"struct Dot:
    at: int

type Either = int | Dot

def seen(dot: Dot) -> int:
    return dot.at

def both(one: int, two: int) -> int:
    return one + two

def turn(ref either: Either):
    either = 1

def named(stdout: Stdout):
    mut row: list[Either] = [Dot(at=4), 5]
    mut maybe: list[int?] = [4, None]
    mut words: list[str?] = ["a", None]
    ref item = maybe[0]
    if item is not None:
        item += 1
        stdout.print(both(item, item))
    ref other = maybe[1]
    if other is None:
        other = 7
    stdout.print(both(other, 1))
    other = None
    ref dot = row[0]
    if dot is Dot:
        dot.at += 1
        stdout.print(seen(dot))
        turn(ref dot)
        match dot:
            case Dot(at=_): stdout.print("still a dot")
            case _: stdout.print("turned", dot)
    ref word = words[0]
    if word is not None:
        word += " longer than a text kept in place"
        stdout.print(len(word))
    stdout.print(row, maybe, words)

def looped(stdout: Stdout):
    mut row: list[Either] = [Dot(at=4), 5]
    mut maybe: list[int?] = [4, None]
    for ref item in maybe:
        if item is None: continue
        item += len(maybe)
        stdout.print(both(item, 1))
    for ref item in row:
        if item is not Dot:
            item = Dot(at=item + len(row))
        stdout.print(seen(item))
    mut keyed: dict[str, Either] = {"a": 4, "b": Dot(at=6)}
    for key, ref value in keyed.items():
        match value:
            case Dot(at=_): stdout.print(key, seen(value))
            case _: value = Dot(at=value + 1)
    stdout.print(row, maybe, keyed)

def locked(row: list[Either], maybe: int?, stdout: Stdout):
    shared cell = maybe
    lock cell as ref held:
        if held is not None and both(held, 1) > 0:
            held += 1
            stdout.print(both(held, held))
        held = None
    shared one = row[0]
    lock one as ref held:
        if held is Dot:
            stdout.print(seen(held))
            held = 4
        match held:
            case Dot(at): stdout.print("dot", at)
            case _:
                held += 2
                stdout.print(both(held, held))

def main(stdout: Stdout):
    named(stdout)
    looped(stdout)
    locked([Dot(at=4), 5], maybe=4, stdout=stdout)
    mut held: Either = Dot(at=1)
    stdout.print(held)
    held = 4
    match held:
        case Dot(at): stdout.print("dot", at)
        case _: stdout.print(both(held, 1))
"#;

const PLACES_CHECKED_PRINT: &str = r#"10
8
5
turned 1
34
[1, 5] [5, None] ["a longer than a text kept in place", None]
7
4
7
b 6
[Dot(at=4), Dot(at=7)] [6, None] {"a": Dot(at=5), "b": Dot(at=6)}
10
4
12
Dot(at=1)
5
"#;

/// An item a `ref` name stands for, or what a `lock` holds, is what a check of the name has shown:
/// a value after `is not None`, and one member of its union after `is` or in its case. Each is
/// written in as the place it is, which the check didn't reach, so a program using it as what it
/// was shown to be didn't build. So is a name matched against a member it wasn't last given.
#[test]
fn a_place_is_what_a_check_of_its_name_has_shown() -> std::io::Result<()> {
    if !ready() {
        return Ok(());
    }
    prints_holding_nothing("places_checked", PLACES_CHECKED, PLACES_CHECKED_PRINT)
}

/// `case Mood():` takes a `Mood` whichever of its cases it is, in a union, an optional, a tuple and
/// a list too: the check took it, and then it couldn't be built.
#[test]
fn an_enum_is_taken_whole_in_a_union() -> std::io::Result<()> {
    if !ready() {
        return Ok(());
    }
    prints_holding_nothing(
        "an_enum_taken_whole_in_a_union",
        include_str!("../fixtures/an_enum_taken_whole_in_a_union.fen"),
        include_str!("../fixtures/an_enum_taken_whole_in_a_union.out"),
    )
}

/// A field checked to be one type of its union goes to a function that takes the whole union as
/// `ref`, which can put another there. It passed the check, then didn't build. What's written in the
/// same line and changes something else leaves what the check showed as it was.
#[test]
fn a_checked_field_is_given_where_another_type_can_be_put_in_it() -> std::io::Result<()> {
    if !ready() {
        return Ok(());
    }
    prints_in_both_builds(
        "checked_field_given",
        r#"struct Round:
    size = 1
    names = ["a round's name"]

struct Square:
    sides = 4

struct Holder:
    shape: Round | Square = Round()
    count = 0

    def turn(ref self) -> int:
        self.shape = Square()
        return 1

def swap(ref shape: Round | Square) -> int:
    if shape is Round:
        shape = Square()
    else:
        shape = Round()
    return 1

def add(ref count: int) -> int:
    count += 1
    return count

def main(stdout: Stdout):
    mut holder = Holder()
    if holder.shape is Round and add(ref holder.count) > 0:
        holder.shape.size += add(ref holder.count)
        holder.shape.names[0] += str(add(ref holder.count))
    stdout.print(holder)
    if holder.shape is Round: _ = swap(ref holder.shape)
    stdout.print(holder)
    if holder.shape is Square: _ = swap(ref holder.shape)
    if holder.shape is Round:
        sizes = [holder.shape.size + add(ref holder.count) for _ in range(3)]
        stdout.print(sizes, holder.turn(), holder)
"#,
        "Holder(shape=Round(size=3, names=[\"a round's name3\"]), count=3)\nHolder(shape=Square(sides=4), count=3)\n[5, 6, 7] 1 Holder(shape=Square(sides=4), count=6)\n",
    )
}

/// A type parameter called what a type is: one of the program's, one of its own that the library has
/// too, and one only the library has.
const PARAMETERS_CALLED_TYPES: &str = r#"from std import json

struct Item:
    n: int

struct Deque:
    size: int

struct Pair[Item]:
    left: Item
    right: Item

    def swapped(self) -> Pair[Item]:
        items: list[Item] = [self.right, self.left]
        return Pair(items[0], items[1])

    def beside[Deque](self, other: Deque) -> (Item, Deque):
        return self.left, other

enum Tree[Item]:
    Leaf(item: Item)
    Empty

error Bad:
    Low(n: int)

def lent(n: int) -> with Item fails Bad:
    if n > 9:
        fail .Low(n)
    held = Item(n)
    lend held

def made(n: int) -> Iterator[Item]:
    for at in range(n):
        kept: list[Item] = [Item(at)]
        yield kept[0]

def through[Item](item: Item) -> (Item, int) fails Bad:
    with lent(3)? as held:
        return item, held.n

def over[Item](item: Item) -> list[(Item, int)]:
    return [(item, row.n) for row in made(3)]

def first[Deque](items: list[Deque]) -> Deque:
    mut found = list[Deque]()
    for item in items:
        found.append(item)
    return found[0]

def read[Item: Deserializable](text: str) -> Item fails ParseError:
    return json.loads[Item](text)?

def counted[Path](items: list[Path]) -> dict[str, list[Path]]:
    return {"all": items}

def main(stdout: Stdout) fails Bad | ParseError:
    pair = Pair("a", "b").swapped()
    leaf: Tree[Deque] = .Leaf(Deque(2))
    stdout.print(pair, pair.beside(4), leaf, Item(n=1))
    stdout.print(through("x")?, over(True), first(["a"]), first([Deque(1)]), counted(["a"]))
    text = json.dumps(Pair(left=1, right=2))
    stdout.print(text, read[Pair[int]](text)?, read[Item]("{\"n\": 4}")?)
"#;

/// The function's own `Item` hides the program's in it, but not in what's written into it: a `with`
/// source or a generator that makes an `Item` means the type, and so does what saves and loads one.
#[test]
fn a_type_parameter_can_be_called_what_a_type_is() -> std::io::Result<()> {
    if !ready() {
        return Ok(());
    }
    prints_in_both_builds(
        "parameters_called_types",
        PARAMETERS_CALLED_TYPES,
        r#"Pair(left="b", right="a") ("b", 4) Tree.Leaf(item=Deque(size=2)) Item(n=1)
("x", 3) [(True, 0), (True, 1), (True, 2)] a Deque(size=1) {"all": ["a"]}
{"left": 1, "right": 2} Pair(left=1, right=2) Item(n=4)
"#,
    )
}
