//! Constants: names at the top level of a file, computed before the program runs from
//! literals, collections and calls to functions that take no capabilities. Nothing changes
//! them, and none can depend on itself.

use fennec_check::Type;

use crate::{problems, returns};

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
