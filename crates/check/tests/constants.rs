//! Constants: names at the top level of a file, computed before the program runs from
//! literals, collections and calls to functions that take no capabilities. Nothing changes
//! them, and none can depend on itself.

use fennec_check::Type;

use crate::{problems, problems_as_written, returns};

#[test]
fn constants_have_the_type_of_their_value() {
    let program = "
        KEYWORDS = {'def', 'if', 'else'}
        LIMIT = 10
        TWICE: int = LIMIT * 2
        SQUARES = [n * n for n in range(LIMIT)]
        FIRST = square(3)

        def square(n: int) -> int:
            return n * n

        def main(stdout: Stdout):
            stdout.print('if' in KEYWORDS, TWICE + 1, SQUARES[0] + FIRST)
            stdout.print(LIMIT + 'a', KEYWORDS + 1)

        def limit() -> int:
            return LIMIT
    ";
    assert_eq!(
        problems(program),
        [
            "can't use `+` on an int and a str @ LIMIT + \"a\"",
            "can't use `+` on a set and an int @ KEYWORDS + 1"
        ]
    );
    assert_eq!(returns("LIMIT = 10\n\ndef limit() -> int:\n    return LIMIT\n", "limit"), Ok(Type::Int));
}

#[test]
fn a_constant_written_with_a_type_has_that_type() {
    assert_eq!(problems("LIMIT: float = 10\n"), Vec::<String>::new());
    assert_eq!(
        problems("LIMIT: float = int(10)\n"),
        ["`LIMIT` should be a float, but this is an int @ int(10)"]
    );
    assert_eq!(
        problems("NAMES: list[str] = []\n\ndef main(stdout: Stdout):\n    stdout.print(NAMES)\n"),
        Vec::<String>::new()
    );
    assert_eq!(problems("NAMES = []\n"), ["can't tell what this empty list holds @ []"]);
}

#[test]
fn a_constant_cant_depend_on_itself() {
    let program = "
        WIDTH = HEIGHT * 2
        HEIGHT = WIDTH / 2
        SELF = SELF
    ";
    assert_eq!(
        problems(program),
        ["`HEIGHT` depends on itself @ HEIGHT = WIDTH / 2", "`SELF` depends on itself @ SELF = SELF",]
    );
}

#[test]
fn nothing_changes_a_constant() {
    let program = "
        KEYWORDS = {'def', 'if'}
        LIMIT = 10

        def main(stdout: Stdout):
            KEYWORDS.add('while')
            LIMIT = 11
            LIMIT += 1
            for ref word in KEYWORDS:
                pass
            limit: int = 3
            mut copy = KEYWORDS
            copy.add('while')
    ";
    assert_eq!(
        problems(program),
        [
            "`KEYWORDS` is a constant, so it can't change @ KEYWORDS",
            "`LIMIT` is a constant, so it can't change @ LIMIT",
            "`LIMIT` is a constant, so it can't change @ LIMIT",
            "`KEYWORDS` is a constant, so it can't change @ KEYWORDS",
            "`for ref` can't go over a set: its items are what it holds them by, so they can't change where they are @ KEYWORDS",
        ]
    );
}

#[test]
fn a_constant_can_be_hidden_by_a_parameter() {
    let program = "
        LIMIT = 10

        def clamp(LIMIT: str) -> str:
            return LIMIT.upper()
    ";
    assert_eq!(problems(program), Vec::<String>::new());
}

#[test]
fn a_constant_has_no_capabilities_to_pass() {
    let program = "
        SETTINGS = load()

        def load(fs: Fs) -> str:
            return fs.read_text('settings.toml') else ''
    ";
    assert_eq!(problems(program), ["`load` is missing its `fs` argument @ load()"]);
}

#[test]
fn mut_at_the_top_level_is_a_mistake() {
    assert_eq!(
        problems("mut score = 0\n"),
        ["parse: there's no `mut` at the top level of a file, so there's no state shared between functions"]
    );
    assert_eq!(
        problems("print(1)\n"),
        ["parse: only declarations and constants can go at the top level of a file"]
    );
    assert_eq!(problems("a.b = 1\n"), ["parse: a constant is one name, like `LIMIT = 10`"]);
}

/// A constant's value takes its type from the one written, as a local name's does: `255` for a `u8`
/// and `[1, "a"]` for a `list[int | str]` were refused.
#[test]
fn a_constants_value_takes_the_type_written() {
    for constant in [
        "LIMIT: u8 = 255",
        "HALF: f32? = 0.5",
        "LEVELS: list[u8?] = [1, None]",
        "MIXED: list[int | str] = [1, 'a']",
        "NAMED: dict[str, int | str] = {'a': 1, 'b': 'c'}",
        "PAIR: (u8, f32) = (1, 0.5)",
        "ROOMS: array[int, 2] = [1, 2]",
        "BOX: Box[int | str] = Box(held=1)",
        "KINDS: list[Kind] = [.One, .Two]",
        "KIND: Kind = .One if 1 > 2 else .Two",
    ] {
        let program = format!(
            "struct Box[T]:\n    held: T\n\nenum Kind:\n    One\n    Two\n\nenum Side:\n    One\n    Two\n\n{constant}\n"
        );
        assert_eq!(problems(&program), Vec::<String>::new(), "{constant}");
    }
    assert_eq!(problems("LIMIT: u8 = 256\n").len(), 1);
    assert_eq!(problems("LIMIT: u8 = 'a'\n"), ["`LIMIT` should be a u8, but this is a str @ \"a\""]);
}

/// A constant has no function around it to pass a failure up from or to leave. One that did either
/// passed the check, and then a `?` stopped the build, a failure that nothing handled was held as a
/// value and shown as `Ok(1)`, and a `return` gave back what no one had checked.
#[test]
fn a_constants_value_neither_fails_nor_returns() {
    let program = |value: &str| {
        format!(
            "error Bad:\n    why: int\n\ndef read(n: int) -> int fails Bad:\n    if n > 5:\n        fail Bad(n)\n    return n\n\n\
             def found(n: int) -> int?:\n    return n if n < 5 else None\n\ndef run[T](make: () -> T) -> T:\n    return make()\n\n\
             LIMIT = {value}\n"
        )
    };
    let passed_up = "there's no function here to pass a failure up from";
    for value in [
        "read(1)?",
        "read(1)? + 1",
        "[read(n)? for n in range(3)]",
        "read(1) except why: fail why",
        "found(1) else fail Bad(2)",
    ] {
        let said: Vec<String> = problems(&program(value)).iter().map(|said| said.trim().to_owned()).collect();
        assert_eq!(said, [format!("{passed_up} @ {value}")]);
    }
    for value in ["read(1)", "run(() => read(1)?)"] {
        assert_eq!(problems(&program(value)), [format!("this can fail, but nothing handles it @ {value}")]);
    }
    for (value, at) in [
        ("read(1) except why: return why.why", "return why.why"),
        ("found(1) else return 5", "return 5"),
        ("match 1:\n    case 1: return 'a'\n    case _: 2", "return \"a\""),
    ] {
        assert_eq!(problems(&program(value)), [format!("there's no function here to `return` from @ {at}")]);
    }
    for value in ["read(9) except why: why.why", "found(9) else 5", "run(() => found(9)) else 5"] {
        assert_eq!(problems(&program(value)), Vec::<String>::new());
    }
}

/// A constant's value is held to what a function's body is: a failure among its parts is handled
/// where it's made. Each passed the check, and was shown as `[Ok(1)]`.
#[test]
fn what_can_fail_is_no_part_of_a_constant() {
    for value in
        ["[read()]", "(read(), 2)", "{'a': read()}", "str(read())", "f'{read()}'", "run(() => [read()])"]
    {
        let program = format!(
            "error Bad:\n    why: int\n\ndef read() -> int fails Bad:\n    fail Bad(1)\n\ndef run[T](make: () -> T) -> T:\n    return make()\n\n\
             LIMIT = {value}\n"
        );
        assert_eq!(problems(&program), ["this can fail, but nothing handles it @ read()"], "{value}");
    }
}

/// A generator is used once, and a constant is read by every function, tasks that run at once
/// included, so none holds one.
#[test]
fn a_constant_holds_no_generator() {
    let program = |value: &str| {
        format!(
            "struct Box[T]:\n    held: T\n\ndef count() -> Iterator[int]:\n    yield 1\n\nMADE = {value}\n"
        )
    };
    for value in ["count()", "[count()]", "Box(held=count())", "(n + 1 for n in count())"] {
        let said =
            format!("`MADE` holds a generator, which is used once, so it can't be a constant @ {value}");
        assert_eq!(problems(&program(value)), [said]);
    }
    for value in ["list(count())", "sum(count())", "[count]"] {
        assert_eq!(problems(&program(value)), Vec::<String>::new(), "{value}");
    }
}

/// A field's default and a `where` rule have no function around them either.
#[test]
fn a_fields_default_and_rule_neither_fail_nor_return() {
    let program = |field: &str| {
        format!(
            "error Bad:\n    why: int\n\ndef read(n: int) -> int fails Bad:\n    if n > 5:\n        fail Bad(n)\n    return n\n\n\
             def found(n: int) -> int?:\n    return n if n < 5 else None\n\nstruct Spot:\n    x: int\n    {field}\n"
        )
    };
    let passed_up = "there's no function here to pass a failure up from";
    let unhandled = "this can fail, but nothing handles it";
    let returned = "there's no function here to `return` from";
    for (field, said) in [
        ("y: int = read(1)?", format!("{passed_up} @ read(1)?")),
        ("y = read(1)?", format!("{passed_up} @ read(1)?")),
        ("y: int where read(y)? > 1", format!("{passed_up} @ read(y)? > 1")),
        ("y = read(1)", format!("{unhandled} @ read(1)")),
        ("y: str = str(read(1))", format!("{unhandled} @ read(1)")),
        ("y: int where str(read(y)) != 'a'", format!("{unhandled} @ read(y)")),
        ("y: int = found(1) else return 5", format!("{returned} @ return 5")),
    ] {
        assert_eq!(problems(&program(field)), [said], "{field}");
    }
    assert_eq!(problems(&program("y: int = found(9) else 5")), Vec::<String>::new());
}

/// A `match` in a constant, a field's default or a `where` rule holds blocks, and what a block does
/// is written in there as in a function. Each of these passed the check, then stopped the build.
#[test]
fn a_constants_blocks_are_written_in_as_a_functions_are() {
    let blocks = [
        "with raised(1) as got:\n    got + 1\n",
        "with cleaned(1) as got:\n    got + 1\n",
        "mut total = 0\nfor i in range(3):\n    with raised(i) as got:\n        if got == 1: continue\n        total += got\ntotal\n",
        "shared count = 3\nfor i in parallel(range(4)):\n    lock ref count: count += i\nlock count: count\n",
        "mut pick: Pick = .One(3)\nmatch pick:\n    case .One(ref at): at += 1\n    case .Two: pass\nlen(f\"{pick}\")\n",
        "def inner(n: int) -> int:\n    with raised(n) as got: return got\ninner(3)\n",
        "mut items = [[1], [2]]\nfor at, ref item in enumerate(items): item.append(at)\nlen(items[0])\n",
    ];
    let places = [
        ("MADE = match 1:\n    case 1:\n", 8, "    case _: 0\n"),
        ("struct Box:\n    n: int = match 1:\n        case 1:\n", 12, "        case _: 0\n"),
        ("struct Box:\n    n = match 1:\n        case 1:\n", 12, "        case _: 0\n"),
        (
            "struct Box:\n    n: int\n    m: int where 0 < match m:\n        case 1:\n",
            12,
            "        case _: 0\n",
        ),
        ("enum Shape:\n    Dot(n: int = match 1:\n        case 1:\n", 12, "        case _: 0\n    )\n"),
    ];
    let start = "enum Pick:\n    One(at: int)\n    Two\n\n\
        def raised(n: int) -> with int:\n    lend n + 1\n\n\
        def cleaned(n: int) -> with int:\n    lend n except: _ = str(n)\n\n";
    let mut built = 0;
    for (before, by, after) in places {
        for block in blocks {
            let pad = " ".repeat(by);
            let lines: Vec<String> = block.lines().map(|line| format!("{pad}{line}\n")).collect();
            let source = format!("{start}{before}{}{after}", lines.concat());
            let Ok(mut module) = fennec_syntax::parse(&source) else { continue };
            assert_eq!(fennec_check::check_and_resolve(&mut module).err(), None, "{source}");
            assert_eq!(fennec_check::check_to_emit(&module).err(), None, "{source}");
            let written = format!("{module:?}");
            assert!(!written.contains("lock: true") && !written.contains("RefBind"), "{source}");
            built += 1;
        }
    }
    assert!(built >= 2 * blocks.len(), "{built}");
}

/// A field with no type written is looked at for its type before its block's last call is known
/// to give nothing, and a `with` ending in that call was then taken for one whose value is used,
/// and never written in: it passed the check, then didn't build.
#[test]
fn a_with_ending_in_a_call_is_written_in_where_a_field_takes_its_type() {
    let source = "from std.concurrent import Closed, Crashed, Inbox\n\n\
        def read(inbox: Inbox[str], stdout: Stdout):\n    for text in inbox: stdout.print(text)\n\n\
        struct Held:\n    n: int\n    run = match 1:\n        case 1:\n            \
        def reads(stdout: Stdout) fails Crashed:\n                \
        with launch((inbox) => read(inbox, stdout))? as sender:\n                    \
        sender.send(\"a message\") except Closed(): return\n            reads\n        case _: other\n\n\
        def other(stdout: Stdout) fails Crashed:\n    pass\n\n\
        def main(stdout: Stdout) fails Crashed:\n    Held(1).run(stdout)?\n";
    let mut module = fennec_syntax::parse(source).unwrap();
    assert_eq!(fennec_check::check_and_resolve(&mut module).err(), None);
    let held = module.items.iter().find_map(|item| match item {
        fennec_syntax::Item::Struct(def) if def.name == "Held" => Some(format!("{def:?}")),
        _ => None,
    });
    assert!(held.as_ref().is_some_and(|held| !held.contains("With {")), "{held:?}");
}

/// A field with no type written whose default is a function by name holds any function of that
/// type: it's called as a method is, and given another. It was said to be a function that can't
/// be called.
#[test]
fn a_field_takes_a_functions_type_from_its_default() {
    let source = "def twice(n: int) -> int: return n * 2\n\ndef thrice(n: int) -> int: return n * 3\n\n\
        struct Held:\n    run = twice\n    runs = [twice]\n\n\
        def main(stdout: Stdout):\n    held = Held(run=thrice)\n    \
        stdout.print(held.run(1), Held(runs=[thrice, n => n]).runs[0](2))\n";
    assert_eq!(problems(source), Vec::<String>::new());
}

/// A function that takes a `shared` value holds none, so a constant can be one. It was refused
/// once `shared` was written in, as a mistake in the compiler.
#[test]
fn a_constant_can_be_a_function_that_takes_a_shared_value() {
    let source = "struct Account:\n    total: int\n\n\
        def read(held: shared Account) -> int:\n    lock held as x: return x.total\n\n\
        KEPT = [read]\n\n\
        def main(stdout: Stdout):\n    shared one = Account(3)\n    stdout.print(KEPT[0](one))\n";
    let mut module = fennec_syntax::parse(source).unwrap();
    assert_eq!(fennec_check::check_and_resolve(&mut module).err(), None);
}

/// What's written in a constant's or a field's block is held to what a function's body is, before
/// anything's typed and after. A line setting a place found by what it sets, a `for` naming two
/// things alike, a `def` without `return` and a function kept in what it captures all passed there.
#[test]
fn a_constants_blocks_are_held_to_what_a_functions_are() {
    let mistakes = [
        (
            "mut order = [1, 0]\norder[0], order[order[0]] = 5, 6\n1\n",
            "`order[order[0]]` is found after this line sets `order[0]` @ order[order[0]]",
        ),
        (
            "for x, x in [(1, 2)]: assert x == 2\n1\n",
            "this `for` has two names called `x` @ for x, x in [(1, 2)]",
        ),
        ("def twice(n: int) -> int:\n    n * 2\ntwice(1)\n", "a `def` gives its value with `return` @ n * 2"),
        (
            "shared jobs = list[() -> int]()\ndef waiting() -> int:\n    lock jobs as held: return len(held)\nlock jobs as ref held:\n    held.append(waiting)\n1\n",
            "this stores a function in a `shared` value, and the function captures `jobs`, which is `shared` too",
        ),
    ];
    let places = [
        ("MADE = match 1:\n    case 1:\n", 8, "    case _: 0\n"),
        ("struct Box:\n    n: int = match 1:\n        case 1:\n", 12, "        case _: 0\n"),
    ];
    for (before, by, after) in places {
        for (block, said) in mistakes {
            let pad = " ".repeat(by);
            let lines: Vec<String> = block.lines().map(|line| format!("{pad}{line}\n")).collect();
            let source = format!("{before}{}{after}", lines.concat());
            let mut found = problems(&source);
            found.extend(problems_as_written(&source));
            assert!(found.iter().any(|problem| problem.starts_with(said)), "{source}: {found:?}");
        }
    }
}
