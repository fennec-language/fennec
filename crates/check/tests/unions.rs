//! `A | B`: a value that's exactly one of those types, narrowed by `is` and `match`.

use crate::{helps, in_main_after, problems};

const SHAPES: &str = "struct Circle:
    radius: float

    def area(self) -> float:
        return self.radius

struct Square:
    side: float

    def area(self) -> float:
        return self.side

struct Dot:
    at: int

type Shape = Circle | Square
";

fn with_shapes(body: &str) -> Vec<String> {
    in_main_after(SHAPES, body)
}

#[test]
fn a_member_goes_where_its_union_does_and_order_doesnt_matter() {
    let empty: [&str; 0] = [];
    assert_eq!(with_shapes("s: Shape = Circle(radius=1.0)\nstdout.print(s)\n"), empty);
    assert_eq!(
        with_shapes(
            "shapes: list[Square | Circle] = [Square(side=1.0), Circle(radius=2.0)]\nmore: list[Shape] = shapes\nstdout.print(more)\n"
        ),
        empty
    );
    assert_eq!(with_shapes("n: int | str = 3\nstdout.print(n)\n"), empty);
    assert_eq!(
        with_shapes("s: Shape = Dot(at=1)\nstdout.print(s)\n"),
        ["`s` should be a Circle | Square, but this is a Dot @ Dot(at=1)"]
    );
}

#[test]
fn is_narrows_a_union_to_one_type_and_the_rest() {
    let empty: [&str; 0] = [];
    let body = "s: Shape = Circle(radius=1.0)\nif s is Circle:\n    stdout.print(s.radius)\nelse:\n    stdout.print(s.side)\n";
    assert_eq!(with_shapes(body), empty);
    let body = "s: Shape = Circle(radius=1.0)\nif s is not Square:\n    stdout.print(s.radius)\n";
    assert_eq!(with_shapes(body), empty);
    let body = "n: int | str = 3\nif n is int:\n    stdout.print(n + 1)\n";
    assert_eq!(with_shapes(body), empty);
    assert_eq!(
        problems(&format!("{SHAPES}def radius(s: Shape) -> float:\n    return s.radius\n")),
        ["a Circle | Square has no field `radius` @ s.radius"]
    );
    assert_eq!(
        with_shapes("s: Shape = Circle(radius=1.0)\nstdout.print(s is Dot)\n"),
        ["`Dot` isn't one of the types in a Circle | Square @ Dot"]
    );
}

#[test]
fn a_union_has_a_method_every_member_has() {
    let empty: [&str; 0] = [];
    assert_eq!(with_shapes("s: Shape = Circle(radius=1.0)\nstdout.print(s.area())\n"), empty);
    assert_eq!(problems(&format!("{SHAPES}def area(s: Shape) -> float:\n    return s.area()\n")), empty);
    assert_eq!(
        problems(&format!("{SHAPES}def area(s: Circle | Dot) -> float:\n    return s.area()\n")),
        ["a Dot has no method `area`, so a Circle | Dot doesn't either @ s.area()"]
    );
}

/// A `match` case naming a member narrows the subject to it inside the case, as `is` does: a
/// method only that member has, or a field of its own, reads there.
/// A union with a function member, as a server's `Router | (Request) -> Response`: a named
/// function or an arrow goes where it's wanted, an arrow takes its parameters' types from the one
/// function member, and `case _:` after the other members' cases, or `is` ruling them out, leaves
/// the function to call. With another member left, it can't be called, and a function that
/// doesn't fit the member doesn't go there.
#[test]
fn a_union_with_a_function_member_takes_a_function_and_calls_it_once_narrowed() {
    let fine = "struct Table:\n    rows: int\n\ntype Answerer = Table | (int) -> str\n\ndef twice(number: int) -> str:\n    return str(number * 2)\n\ndef use(answer: Answerer) -> str:\n    match answer:\n        case Table(rows):\n            return str(rows)\n        case _:\n            return answer(3)\n\ndef also(answer: Answerer) -> str:\n    if answer is Table:\n        return f\"table {answer.rows}\"\n    return answer(5)\n\ndef main(stdout: Stdout):\n    stdout.print(use(Table(rows=2)))\n    stdout.print(use((number) => str(number * 2)))\n    stdout.print(use(twice))\n    held: Answerer = (number) => f\"held {number}\"\n    stdout.print(also(held), also(Table(rows=7)))\n    return\n";
    assert_eq!(problems(fine), Vec::<String>::new());
    let left = "struct Table:\n    rows: int\n\nstruct Chart:\n    bars: int\n\n\
        def use(answer: Table | Chart | (int) -> str) -> str:\n    match answer:\n        case Table(rows):\n            \
        return str(rows)\n        case _:\n            return answer(3)\n";
    let wrong = "struct Table:\n    rows: int\n\ndef shown(text: str) -> str:\n    return text\n\n\
        def use(answer: Table | (int) -> str) -> int:\n    return 1\n\n\
        def main(stdout: Stdout):\n    stdout.print(use(shown))\n    return\n";
    assert_eq!(problems(left), ["a Chart | (int) -> str can't be called @ answer"]);
    assert_eq!(
        problems(wrong),
        ["`answer` should be a Table | (int) -> str, but this is a (str) -> str @ shown"]
    );
}

/// What a function type gives back runs on to the end of it, so `(int) -> str | (str) -> str` is
/// one function giving back `str | (str) -> str`, and a union's function member is shown last, as
/// it reads back. A union of two function types, made of two names for them, has no written form:
/// an arrow where one goes could be either, so it's refused naming both, given to a parameter or a
/// name, with nothing else said about it.
#[test]
fn an_arrow_where_a_union_of_two_function_types_goes_names_both() {
    let one = "type Two = (int) -> str | (str) -> str\n\ndef main(stdout: Stdout):\n    held: Two = 5\n    stdout.print(held(1))\n";
    // What `held(1)` gives might be a function, which has no text to print.
    assert_eq!(
        problems(one),
        [
            "`held` should be a (int) -> str | (str) -> str, but this is an int @ 5",
            "printing this would show a function when `str | (str) -> str` holds one, and a function has no text @ held(1)",
        ]
    );
    let names = "type Shown = (int) -> str\ntype Measured = (str) -> str\ntype Two = Shown | Measured\n\n\
        def keep(answer: Two) -> Two:\n    return answer\n\n";
    let said = "this arrow could be either `(int) -> str` or `(str) -> str`, so what its parameters are can't be told";
    let passed = format!("{names}def main(stdout: Stdout):\n    _ = keep((number) => f\"{{number}}\")\n");
    assert_eq!(problems(&passed), [format!("{said} @ (number) => f\"{{number}}\"")]);
    assert_eq!(helps(&passed), ["write a nested `def` with its parameters' types, and pass it by its name"]);
    let held = format!(
        "{names}def main(stdout: Stdout):\n    held: Two = (number) => f\"{{number}}\"\n    _ = keep(held)\n"
    );
    assert_eq!(problems(&held), [format!("{said} @ (number) => f\"{{number}}\"")]);
}

#[test]
fn a_match_case_narrows_its_subject_to_the_member_it_names() {
    let empty: [&str; 0] = [];
    let narrowed = format!(
        "{SHAPES}def size(s: Shape) -> float:\n    match s:\n        case Circle(radius=_):\n            return s.radius\n        case Square(side=_):\n            return s.side\n"
    );
    assert_eq!(problems(&narrowed), empty);
    let outside = format!(
        "{SHAPES}def size(s: Shape) -> float:\n    match s:\n        case Circle(radius=_):\n            pass\n        case Square(side=_):\n            pass\n    return s.radius\n"
    );
    assert_eq!(problems(&outside).len(), 1, "{:?}", problems(&outside));
}

/// A `with` source each of a union's types has, called on a name holding the union, runs the one
/// of the type the value holds, as it does narrowed with `is` or a `match` case. Called on a
/// field, which `is` doesn't narrow, it's refused, with a fix that names it first.
#[test]
fn a_with_source_on_a_union_runs_the_member_it_holds() {
    let store = "error Nope:\n    why: str\n\nstruct Transaction:\n    log: str\n\nstruct Lite:\n    name: str\n\n    def transaction(self) -> with Transaction fails Nope:\n        lend Transaction(log=\"lite\") except:\n            pass\n\nstruct Postgres:\n    host: str\n\n    def transaction(self) -> with Transaction fails Nope:\n        lend Transaction(log=\"pg\") except:\n            pass\n\ntype Store = Lite | Postgres\n\nstruct Holder:\n    db: Store\n\n";
    let direct = format!(
        "{store}def used(store: Store) -> str fails Nope:\n    with store.transaction()? as tx:\n        return tx.log\n    return \"\"\n"
    );
    assert_eq!(problems(&direct), Vec::<String>::new());
    let matched = format!(
        "{store}def used(store: Store) -> str fails Nope:\n    match store:\n        case Lite(name=_):\n            with store.transaction()? as tx:\n                return tx.log\n        case Postgres(host=_):\n            return \"pg\"\n    return \"\"\n"
    );
    assert_eq!(problems(&matched), Vec::<String>::new());
    let field = format!(
        "{store}def used(holder: Holder) -> str fails Nope:\n    with holder.db.transaction()? as tx:\n        return tx.log\n    return \"\"\n"
    );
    assert_eq!(problems(&field), Vec::<String>::new());
    let item = field.replace("holder: Holder", "holders: list[Holder]").replace("holder.db", "holders[0].db");
    let said = "`transaction` is a `with` source each type in a Lite | Postgres has, called on what `is` can't narrow @ holders[0].db.transaction()";
    assert_eq!(problems(&item), [said]);
    assert!(helps(&item).iter().any(|help| help.contains("`db = holders[0].db`")), "{:?}", helps(&item));
}

#[test]
fn a_match_over_a_union_handles_each_member() {
    let empty: [&str; 0] = [];
    let both = "def name(s: Shape) -> str:\n    match s:\n        case Circle(radius): return \"c\"\n        case Square(side): return \"s\"\n";
    assert_eq!(problems(&format!("{SHAPES}{both}")), empty);
    let one = "def name(s: Shape) -> str:\n    match s:\n        case Circle(radius): return \"c\"\n";
    assert_eq!(problems(&format!("{SHAPES}{one}")), ["this `match` doesn't handle `Square` @ s"]);
    let rest = "def name(s: Shape) -> str:\n    match s:\n        case Circle(radius): return \"c\"\n        case _: return \"other\"\n";
    assert_eq!(problems(&format!("{SHAPES}{rest}")), empty);
}

/// A name last given one member is matched as that member, unless a case names another.
#[test]
fn a_match_on_a_name_last_given_one_member_handles_that_one() {
    let empty: [&str; 0] = [];
    let matched = |cases: &str| with_shapes(&format!("mut s: Shape = Circle(radius=1.0)\nmatch s:\n{cases}"));
    let circle = "    case Circle(radius): stdout.print(radius)\n";
    assert_eq!(matched(circle), empty);
    assert_eq!(
        matched("    case Square(side): stdout.print(side)\n"),
        ["this `match` doesn't handle `Circle` @ s"]
    );
    assert_eq!(matched(&format!("{circle}    case Square(side): stdout.print(side)\n")), empty);
}

#[test]
fn a_union_has_no_none_no_member_twice_and_no_type_parameter() {
    assert_eq!(
        helps("def f(x: str | None) -> int:\n    return 1\n"),
        ["write `str?`: an optional says it can be missing"]
    );
    assert_eq!(
        helps(
            "struct A:\n    n: int\n\nstruct B:\n    n: int\n\ndef f(x: A | B | None) -> int:\n    return 1\n"
        ),
        ["write `(A | B)?`: an optional says it can be missing"]
    );
    assert_eq!(
        problems("def f(x: int | int) -> int:\n    return 1\n"),
        ["`int` is in this union twice @ int"]
    );
    assert_eq!(
        problems("def f[T](x: T | int) -> int:\n    return 1\n"),
        ["`T` is a type parameter, which can't be part of a union @ T"]
    );
}

#[test]
fn a_union_is_a_key_when_each_type_in_it_is() {
    let empty: [&str; 0] = [];
    let keyed = "counts: dict[int | str, int] = {1: 2, \"a\": 3}\nseen: set[Dot | str] = {Dot(at=1), \"x\"}\nstdout.print(counts, seen)\n";
    assert_eq!(with_shapes(keyed), empty);
    // A float field is fine: it hashes as `==` has it.
    assert_eq!(with_shapes("shapes: dict[Shape, int] = {}\nstdout.print(shapes)\n"), empty);
}

#[test]
fn a_union_fits_an_interface_every_type_in_it_fits() {
    let empty: [&str; 0] = [];
    let interface = "interface HasArea:\n    def area(self) -> float\n\ndef total[T: HasArea](items: list[T]) -> float:\n    return sum(item.area() for item in items)\n\n";
    let fits = format!(
        "{SHAPES}{interface}def main(stdout: Stdout):\n    shapes: list[Shape] = [Circle(radius=1.0)]\n    stdout.print(total(shapes))\n"
    );
    assert_eq!(problems(&fits), empty);
    let not = format!(
        "{SHAPES}{interface}def main(stdout: Stdout):\n    dots: list[Circle | Dot] = [Dot(at=1)]\n    stdout.print(total(dots))\n"
    );
    assert_eq!(
        helps(&not),
        ["give `Dot` the method `def area(self) -> float`"],
        "the member that doesn't fit is named"
    );
}

#[test]
fn one_of_several_errors_can_be_optional() {
    let declared = "error Alpha:\n    at: int\n\nerror Beta:\n    at: int\n\ndef pick(which: int) -> (Alpha | Beta)?:\n    if which == 0:\n        return None\n    return Alpha(at=which)\n";
    assert_eq!(in_main_after(declared, "stdout.print(pick(0) is None)\n"), Vec::<String>::new());
}

/// Two copies of one generic type in a union have one name between them, so a `case` can't say which
/// it takes, and neither is handled by one.
#[test]
fn a_case_names_a_generic_member_only_when_one_has_the_name() {
    let program = "struct Box[T]:
    one: T

def said(it: Box[int] | MEMBER) -> str:
    match it:
        case Box(one): return f\"{one + 1}\"
";
    let found = problems(&program.replace("MEMBER", "Box[str]"));
    assert_eq!(found.len(), 1, "{found:?}");
    assert!(found.iter().all(|one| one.contains("doesn't handle `Box[int]` or `Box[str]`")), "{found:?}");
    let found = problems(&program.replace("MEMBER", "str"));
    assert_eq!(found.len(), 1, "{found:?}");
    assert!(found.iter().all(|one| one.contains("doesn't handle `str`")), "{found:?}");
}

/// `thing is Walker` of one that may be `None` said it was "always a (Tower | Walker)?".
#[test]
fn is_on_an_optional_union_asks_for_none_first() {
    let program = |test: &str| {
        format!(
            "struct Walker:\n    steps: int\n\nstruct Tower:\n    name: str\n\n\
             def f(thing: (Tower | Walker)?) -> int:\n    if {test}: return thing.steps\n    return 0\n"
        )
    };
    let asked = program("thing is Walker");
    // Said once: what the `if` holds is a `Walker`, as it was asked about.
    assert_eq!(problems(&asked), ["this might be None @ thing"]);
    assert_eq!(
        helps(&asked).first().map(String::as_str),
        Some("ask that first, as `thing is not None and thing is Walker`")
    );
    assert_eq!(problems(&program("thing is not None and thing is Walker")), Vec::<String>::new());
}

/// A row of several types was told to be an enum, though a written union holds it as it is.
#[test]
fn a_collection_of_several_types_is_told_the_union_to_write() {
    let help = |line: &str| helps(&format!("def f():\n    held = {line}\n    _ = held\n")).remove(0);
    let said = |written: &str| {
        format!(
            "a value has one type: say each one it may hold, as `{written} = ...`, or convert one side, as `str(count)`"
        )
    };
    assert_eq!(help("{'name': 'bo', 'age': 3, 'admin': True}"), said("row: dict[str, bool | int | str]"));
    assert_eq!(help("[1, 'a', 2]"), said("items: list[int | str]"));
    assert!(!help("[0.5, int(1)]").contains("list["));
    let written = "def f():\n    row: dict[str, bool | int | str] = {'name': 'bo', 'age': 3, 'admin': True}\n    _ = row\n";
    assert_eq!(problems(written), Vec::<String>::new());
}

/// `is` can't ask for a type that takes types in brackets, and each message says to `match`
/// instead: one said `Circle` is no value, to make one, and others to ask `is` after all.
#[test]
fn what_is_cant_ask_says_to_match() {
    let program = "
        struct Circle[T]:
            radius: T

            def drawn(self) -> int:
                return 1

        struct Square:
            side: int

        def pick(size: int) -> Circle[int] | Square:
            if size > 0: return Circle(size)
            return Square(size)

        def listed(size: int) -> int | list[int]:
            if size > 0: return size
            return [size]

        def main(stdout: Stdout):
            shape = pick(2)
            some = listed(2)
            stdout.print(shape is Circle, shape is not Circle[int], some is list, shape is Square)
            stdout.print(shape.drawn(), pick(3).drawn())
    ";
    let cant = "`is` can't ask for a type that takes types in brackets, as `Circle` does, yet";
    let missing = "a Square has no method `drawn`, so a Circle[int] | Square doesn't either";
    assert_eq!(
        problems(program),
        [
            format!("{cant} @ Circle"),
            format!("{cant} @ Circle[int]"),
            "`is` can't ask for a type that takes types in brackets, as `list` does, yet @ list".to_owned(),
            format!("{missing} @ shape.drawn()"),
            format!("{missing} @ pick(3).drawn()"),
        ]
    );
    let asks = "ask with `match shape:` and `case Circle():`";
    let gives = "give a Square a `def drawn(self)` too, or";
    assert_eq!(
        helps(program),
        [
            asks.to_owned(),
            asks.to_owned(),
            "ask about the union's other types, as `some is not int` where the rest is an int".to_owned(),
            format!("{gives} narrow it first, with `match shape:` and `case Circle():`"),
            format!(
                "{gives} give it a name first, as `held = pick(3)`, then ask with `match held:` and `case Circle():`"
            ),
        ]
    );
}

/// A value of a union met where one of its types goes is told which one, and how to ask for it,
/// and not to convert it, to define an operator for the union, or to give `int` a method.
#[test]
fn a_union_where_one_of_its_types_goes_is_told_how_to_ask_for_it() {
    let program = |line: &str| {
        format!(
            "
struct Box:
    size: int

def find(at: int) -> int | str:
    if at > 1: return at
    return \"none\"

def names(at: int) -> list[str] | int:
    if at > 1: return [\"ann\"]
    return at

def ready(at: int) -> bool | str:
    if at > 1: return at > 2
    return \"no\"

def box(at: int) -> Box | int:
    if at > 1: return Box(size=at)
    return at

def pair(at: int) -> (int, int) | int:
    if at > 1: return (at, at)
    return at

def twice(count: int) -> int:
    return count * 2

def three(at: int) -> Box | int | str:
    if at > 1: return Box(size=at)
    if at > 0: return at
    return \"none\"

def either(one: int | str):
    assert one is int

def main(stdout: Stdout):
    found = find(1)
    texts = [\"a\", \"b\"]
    {line}
    stdout.print(found, texts)
"
        )
    };
    let int = "only an int goes here: ask `if found is int:`";
    let list = "only a list[str] goes here: give it a name first, as `held = names(1)`, then ask with `match held:` and `case list():`";
    let bool =
        "only a bool goes here: give it a name first, as `held = ready(1)`, then ask `if held is bool:`";
    for (line, help) in [
        ("stdout.print(twice(found))", int),
        ("stdout.print(found + 1, -found)", int),
        ("stdout.print(found < 3)", int),
        ("stdout.print(texts[found])", int),
        ("stdout.print(1 | found)", int),
        ("stdout.print(float(found))", int),
        ("mut sum = 1\n    sum += found\n    stdout.print(sum)", int),
        ("count: int = found\n    stdout.print(count)", int),
        ("stdout.print(found + 1.5)", int),
        ("stdout.print(found in texts)", "only a str goes here: ask `if found is str:`"),
        ("stdout.print(found + find(2))", "it's one of these at a time: ask `if found is int:`"),
        ("for text in names(1): stdout.print(text)", list),
        ("stdout.print(names(1)[0])", list),
        ("stdout.print(\"a\" in names(1))", list),
        ("if ready(1): stdout.print(1)", bool),
        ("stdout.print(not ready(1))", bool),
        (
            "stdout.print(copy(box(1), size=3))",
            "only a Box goes here: give it a name first, as `held = box(1)`, then ask `if held is Box:`",
        ),
        ("stdout.print(found.upper())", "narrow it first, as `if found is str:`"),
        ("stdout.print(found.missing())", "ask which of them it is first, then call a method that one has"),
        (
            "either(three(1))",
            "only an int or a str goes here: give it a name first, as `held = three(1)`, then ask `if held is not Box:`",
        ),
        ("held = three(1)\n    either(held)", "only an int or a str goes here: ask `if held is not Box:`"),
        // What takes a union as it is keeps its own change.
        ("stdout.print(\"a\" + found)", "write it as an f-string: `f\"a{found}\"`"),
        // None of a union's types goes there, so asking which it is says nothing.
        ("stdout.print({\"a\": 1}[box(1)])", "look it up by a str"),
    ] {
        let mut said = helps(&program(line));
        said.dedup();
        assert_eq!(said, [help], "{line}");
    }
}

/// A function given where what it gives goes is told to be called, with the change that does it
/// when it takes nothing.
#[test]
fn a_function_that_was_not_called_is_told_to_be() {
    let program = |line: &str| {
        format!(
            "
struct Box:
    size: int

def total() -> int:
    return 1

def names() -> list[str]:
    return [\"ann\"]

def ready(late=False) -> bool:
    return late

def box() -> Box:
    return Box(size=1)

def twice(count: int) -> int:
    return count * 2

def run(work: (int) -> int) -> int:
    return work(1)

def main(stdout: Stdout):
    texts = [\"a\", \"b\"]
    {line}
    stdout.print(texts)
"
        )
    };
    let called = |name: &str| format!("`{name}` is a function: call it, as `{name}()`");
    for (line, name) in [
        ("stdout.print(total + 1)", "total"),
        ("stdout.print(\"a\" + total)", "total"),
        ("stdout.print(total < 3)", "total"),
        ("stdout.print(-total)", "total"),
        ("stdout.print(twice(total))", "total"),
        ("stdout.print(texts[total])", "total"),
        ("stdout.print(float(total))", "total"),
        ("stdout.print(names[0])", "names"),
        ("stdout.print(len(names))", "names"),
        ("stdout.print(\"a\" in names)", "names"),
        ("stdout.print(\", \".join(names))", "names"),
        ("for name in names: stdout.print(name)", "names"),
        ("stdout.print(box.size)", "box"),
        ("if ready: stdout.print(1)", "ready"),
        ("while not ready: stdout.print(1)", "ready"),
        ("mut sum = 1\n    sum += total\n    stdout.print(sum)", "total"),
        ("stdout.print(max(total, 2))", "total"),
        ("stdout.print(total if texts == [] else 2)", "total"),
    ] {
        assert_eq!(helps(&program(line)), [called(name)], "{line}");
    }
    // The name holds what its type says after that, so what reads it is told nothing more.
    assert_eq!(helps(&program("count: int = total\n    stdout.print(count, count + 1)")), [called("total")]);
    assert_eq!(
        helps(&program("stdout.print(twice + 1)")),
        ["`twice` is a function: call it, as `twice(count)`"]
    );
    // A function where one of another shape goes isn't one to call.
    assert_eq!(helps(&program("stdout.print(run(total))")), [""]);
}

#[test]
fn a_list_goes_where_a_union_does_by_a_name_with_its_type() {
    let program = |lines: &str| {
        format!(
            "struct Node:\n    kids: list[int | str] | bool\n\ndef main(stdout: Stdout):\n    ones = [1]\n    table = {{\"a\": 1}}\n    {lines}\n    stdout.print(ones, table)\n"
        )
    };
    let first = |named: &str| {
        format!(
            "what goes where a union does is one of its types: give this a name with that type first, as `{named} = ...`, and give that name here"
        )
    };
    for (line, named) in [
        ("kids: list[int | str] | bool = ones\n    stdout.print(kids)", "items: list[int | str]"),
        ("kids: list[int | str] | bool = []\n    stdout.print(kids)", "items: list[int | str]"),
        ("kids: (list[int?] | bool)? = ones\n    stdout.print(kids)", "items: list[int?]"),
        ("stdout.print(Node(ones))", "items: list[int | str]"),
        ("kids: set[int | str] | bool = {1}\n    stdout.print(kids)", "seen: set[int | str]"),
        ("kids: dict[str, int | str] | bool = table\n    stdout.print(kids)", "rows: dict[str, int | str]"),
        (
            "mut kids: list[int | str] | bool = True\n    kids = ones\n    stdout.print(kids)",
            "items: list[int | str]",
        ),
    ] {
        assert_eq!(helps(&program(line)), [first(named)], "{line}");
    }
    // Following it is fine.
    let named =
        "items: list[int | str] = ones\n    kids: list[int | str] | bool = items\n    stdout.print(kids)";
    let empty: [&str; 0] = [];
    assert_eq!(problems(&program(named)), empty);
    // Items of another type wouldn't go there by a name either, and with two lists which is meant
    // can't be told.
    for line in [
        "kids: list[float | str] | bool = ones\n    stdout.print(kids)",
        "kids: list[int | str] | list[int | bool] = ones\n    stdout.print(kids)",
    ] {
        assert_eq!(helps(&program(line)), [""], "{line}");
    }
    let mixed = "kids: dict[str, int | str] | bool = {\"a\": 1, \"b\": \"c\"}\n    stdout.print(kids)";
    assert_eq!(
        problems(&program(mixed)),
        ["this dict's values mix an int and a str @ {\"a\": 1, \"b\": \"c\"}"]
    );
    // Items that don't mix are said to, and nothing of where the list goes. What else is wrong is.
    let two =
        "kids: list[int | str] | bool = [1, \"a\"]\n    count: str = ones\n    stdout.print(kids, count)";
    assert_eq!(
        problems(&program(two)),
        [
            "this list mixes an int and a str @ [1, \"a\"]",
            "`count` should be a str, but this is a list[int] @ ones"
        ]
    );
    let nothing = "count: str = []\n    stdout.print(count)";
    assert_eq!(problems(&program(nothing)).len(), 1);
    for line in [
        "kids: list[int | str] | bool = [1, \"a\"]\n    stdout.print(kids)",
        "mut kids: list[int | str] | bool = True\n    kids = [1, \"a\"]\n    stdout.print(kids)",
        "stdout.print(Node([1, \"a\"]))",
    ] {
        assert_eq!(problems(&program(line)), ["this list mixes an int and a str @ [1, \"a\"]"], "{line}");
    }
}

#[test]
fn a_name_given_what_might_be_missing_holds_what_its_type_says() {
    let program = |lines: &str| {
        format!(
            "def some() -> list[int]?:\n    return [1]\n\ndef pair() -> (int, str)?:\n    return (1, \"a\")\n\ndef main(stdout: Stdout):\n    {lines}\n"
        )
    };
    let empty: [&str; 0] = [];
    for line in [
        "mut items: list[int | str]? = some()\n    if items is not None:\n        items.append(\"more\")\n    stdout.print(items)",
        "mut both: (int?, str)? = pair()\n    if both is not None:\n        both = (None, \"b\")\n    stdout.print(both)",
    ] {
        assert_eq!(problems(&program(line)), empty, "{line}");
    }
    // So does one that's `None` on one side of an `if` and holds something on the other.
    let either = "mut both: (int?, str)? = None\n    if some() is None:\n        both = pair()\n    else:\n        both = (1, \"b\")";
    assert_eq!(problems(&program(&format!("{either}\n    stdout.print(both)"))), empty);
    let line = format!("{either}\n    if both is not None:\n        stdout.print(both[0] + 1)");
    assert_eq!(problems(&program(&line)), ["this might be None @ both[0]"]);
    let line = "both: (int?, str)? = pair()\n    if both is not None:\n        stdout.print(both[0] + 1)";
    assert_eq!(problems(&program(line)), ["this might be None @ both[0]"]);
}

#[test]
fn a_tuple_passed_with_ref_can_come_back_with_any_of_its_types() {
    let program = |lines: &str| {
        format!(
            "def put(ref into: (int, int | str)):\n    into = (1, \"text\")\n\ndef main(stdout: Stdout):\n    mut both: (int, int | str) = (1, 2)\n    {lines}\n"
        )
    };
    let empty: [&str; 0] = [];
    assert_eq!(problems(&program("both = (1, 3)\n    stdout.print(both[1] + 1)")), empty);
    assert_eq!(
        problems(&program("put(ref both)\n    stdout.print(both[1] + 1)")),
        ["can't use `+` on an int | str and an int @ both[1] + 1"]
    );
}
