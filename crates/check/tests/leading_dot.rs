//! A leading-dot case like `.Int(value)` takes its enum from the type expected where it's
//! written: a parameter's, a field's, the return type, a name's declared type, the other side of
//! `==`, or the item type of the collection it goes in. Only with nothing expected is a case more
//! than one enum has ambiguous.

use crate::problems;

const ENUMS: &str = "
    enum Tok:
        Int(value: int)
        Name(text: str)
        Eof

    enum ExprKind:
        Int(value: int)
        Name(text: str)

    struct Expr:
        kind: ExprKind
";

fn with_enums(code: &str) -> Vec<String> {
    problems(&format!("{}\n{}", crate::dedent(ENUMS), crate::dedent(code)))
}

#[test]
fn the_return_type_chooses_the_enum() {
    let program = "
        def literal(tok: Tok) -> ExprKind?:
            match tok:
                case .Int(value): return .Int(value)
                case .Name(text): return .Name(text)
                case .Eof: return None
    ";
    assert_eq!(with_enums(program), Vec::<String>::new());
}

#[test]
fn a_parameter_or_field_chooses_the_enum() {
    let program = "
        def show(kind: ExprKind) -> str:
            match kind:
                case .Int(value): return str(value)
                case .Name(text): return text

        def main(stdout: Stdout):
            stdout.print(show(.Int(1)), show(kind=.Name('x')))
            expr = Expr(.Int(2))
            stdout.print(Expr(kind=.Name('y')).kind == expr.kind)
    ";
    assert_eq!(with_enums(program), Vec::<String>::new());
}

#[test]
fn a_name_or_the_other_side_of_equals_chooses_the_enum() {
    let program = "
        def main(stdout: Stdout):
            mut tok: Tok = .Int(1)
            tok = .Name('x')
            mut expr = Expr(.Int(1))
            expr.kind = .Name('y')
            stdout.print(tok == .Name('x'), .Int(1) != tok, tok == .Eof, expr)
    ";
    assert_eq!(with_enums(program), Vec::<String>::new());
}

/// A collection's item type chooses the enum too: a list's `append` and `insert`, a set's `add`,
/// a list or dict written where one holding `Tok` goes, a field given one, and the left side of
/// `in`. Once, each of these was "more than one enum", though the item could only be a `Tok`.
/// Written where nothing says which, as `[.Int(1)]` alone, a shared case is still ambiguous.
#[test]
fn a_collections_item_type_chooses_the_enum() {
    let program = "
        struct Line:
            toks: list[Tok]

        def main(stdout: Stdout):
            mut toks = list[Tok]()
            toks.append(.Int(1))
            toks.insert(0, .Name('x'))
            mut seen = set[Tok]()
            seen.add(.Int(2))
            written: list[Tok] = [.Int(3), .Name('y')]
            keyed: dict[str, list[Tok]] = {'a': [.Int(4)]}
            line = Line(toks=[.Name('z')])
            stdout.print(.Int(1) in toks, .Name('x') not in seen, written, keyed, line.toks)
    ";
    assert_eq!(with_enums(program), Vec::<String>::new());
    let alone = "
        def main(stdout: Stdout):
            toks = [.Int(1)]
            stdout.print(toks)
    ";
    assert_eq!(with_enums(alone), ["more than one enum has a case called `Int` @ .Int(1)"]);
}

#[test]
fn with_nothing_expected_a_shared_case_is_ambiguous() {
    let program = "
        def main(stdout: Stdout):
            stdout.print(.Int(1))
            n = 2
            _ = n == .Name('x')
            stdout.print(.Eof)
    ";
    assert_eq!(
        with_enums(program),
        [
            "more than one enum has a case called `Int` @ .Int(1)",
            "more than one enum has a case called `Name` @ .Name(\"x\")",
        ]
    );
}

#[test]
fn the_expected_enum_has_to_have_the_case() {
    let program = "
        def eof() -> ExprKind:
            return .Eof
    ";
    assert_eq!(with_enums(program), ["`eof` returns an ExprKind, but this is a Tok @ .Eof"]);
}

#[test]
fn running_the_module_names_the_chosen_enum() {
    let source = format!(
        "{}\ndef literal(tok: Tok) -> ExprKind:\n    match tok:\n        case .Int(value): return .Int(value)\n        case _: return .Name(\"?\")\n",
        crate::dedent(ENUMS)
    );
    let mut module = fennec_syntax::parse(&source).unwrap();
    fennec_check::check_and_resolve(&mut module).unwrap();
    let tree = format!("{module:?}");
    assert!(!tree.contains("Variant(\"Int\")") && !tree.contains("Variant(\"Name\")"), "{tree}");
    assert_eq!(tree.matches("Name(\"ExprKind\")").count(), 2, "{tree}");
}

const FAILURES: &str = "
    error DialError:
        NotFound(host: str)
        Closed

    error SaveError:
        Closed
        Full(left: int)
";

fn with_failures(code: &str) -> Vec<String> {
    problems(&format!("{}\n{}", crate::dedent(FAILURES), crate::dedent(code)))
}

/// `fail .Case` is a case of the error the function says it fails with, even if another error has
/// a case by that name too.
#[test]
fn a_failure_takes_its_error_from_what_the_function_says() {
    assert_eq!(
        with_failures(
            "
            def dial(host: str) -> int fails DialError:
                if host == \"\":
                    fail .Closed
                fail .NotFound(host)

            def save() fails SaveError:
                fail .Closed

            def held() -> DialError:
                return .Closed
            "
        ),
        Vec::<String>::new()
    );
}

#[test]
fn a_failure_needs_to_be_able_to_tell_which_error() {
    let problems = with_failures(
        "
        def unsaid():
            fail .Closed
        ",
    );
    assert!(problems.iter().any(|problem| problem.contains("Closed")), "{problems:?}");

    let problems = with_failures(
        "
        def other() fails DialError:
            fail .Full(1)
        ",
    );
    assert!(problems.iter().any(|problem| problem.contains("Full")), "{problems:?}");
}

/// `case Kind.One:` where the type is known is written `case .One:`, as a value is. On a failure
/// that's one of a union, `case Shut.Stuck(name)` says which error's case it is.
#[test]
fn a_case_names_its_type_only_where_the_type_isnt_one() {
    let known = "enum Kind:\n    One\n    Two\n\ndef main(stdout: Stdout):\n    match Kind.One:\n        case Kind.One:\n            stdout.print(1)\n        case _:\n            stdout.print(2)\n";
    let said: Vec<String> =
        problems(known).iter().filter_map(|said| said.split(" @ ").next().map(str::to_owned)).collect();
    assert_eq!(said, ["the type here is known, so write this case as `.One`"]);
    let union = "error Shut:\n    Stuck(name: str)\n    Jammed\n\n    def said(self) -> str:\n        return \"shut\"\n\n\
        error Late:\n    waited: int\n\ndef run(n: int) fails Shut | Late:\n    if n == 1: fail Late(waited=1)\n\n\
        def main(stdout: Stdout):\n    run(0) except why:\n        case Late(waited=_):\n            stdout.print(1)\n            return\n        case Shut.Stuck(name=name):\n            stdout.print(name)\n            return\n        case Shut.Jammed:\n            stdout.print(why)\n            return\n    \
        stdout.print(0)\n";
    let empty: [&str; 0] = [];
    assert_eq!(problems(union), empty);
}

/// Each alternative of an or-pattern is held to `.Case` on its own: `case Open(r) | Shut(r):` names
/// both without their dot. An or-pattern let them all through, std's own among them.
#[test]
fn each_alternative_of_an_or_pattern_writes_its_dot() {
    let program = |arm: &str| {
        format!(
            "enum Door:\n    Open(reason: str)\n    Shut(reason: str)\n    Gone\n\n\
             def said(door: Door) -> str:\n    match door:\n        case {arm}:\n            return reason\n        \
             case .Gone:\n            return \"gone\"\n\ndef main(stdout: Stdout):\n    stdout.print(said(.Open(reason=\"wind\")))\n"
        )
    };
    let said: Vec<String> = problems(&program("Open(reason) | Shut(reason)"))
        .iter()
        .filter_map(|said| said.split(" @ ").next().map(str::to_owned))
        .collect();
    assert_eq!(
        said,
        [
            "the type here is known, so write this case as `.Open`",
            "the type here is known, so write this case as `.Shut`"
        ]
    );
    let empty: [&str; 0] = [];
    assert_eq!(problems(&program(".Open(reason) | .Shut(reason)")), empty);
}

/// Under `except why:`, a `case _:` after cases that took all of every error but one reads
/// `why` as that one, as `case error:` there did: a `Shut` once `Late` is taken.
#[test]
fn case_underscore_reads_the_error_the_cases_before_it_left() {
    let program = "error Shut:\n    Stuck(name: str)\n    Jammed\n\n    def said(self) -> str:\n        return \"shut\"\n\n\
        error Late:\n    waited: int\n\ndef run(n: int) fails Shut | Late:\n    if n == 1: fail Late(waited=1)\n\n\
        def main(stdout: Stdout):\n    run(0) except why:\n        case Late(waited=_):\n            stdout.print(1)\n        \
        case Shut.Stuck(name=name):\n            stdout.print(name)\n        case _:\n            stdout.print(why.said())\n";
    let empty: [&str; 0] = [];
    assert_eq!(problems(program), empty);
    // Before a case takes all of `Late`, `why` is still either.
    let early = program.replace("        case Late(waited=_):\n            stdout.print(1)\n", "");
    let said: Vec<String> =
        problems(&early).iter().filter_map(|said| said.split(" @ ").next().map(str::to_owned)).collect();
    assert_eq!(said, ["an error has no method `said`"]);
}

/// `Choice[int]` is a type as `Tok` is, whichever of its parameters are written.
#[test]
fn a_generic_enum_chooses_its_case() {
    let program = "
        enum Choice[T]:
            Int(value: T)
            Eof

        def first() -> Choice[str]:
            return .Int(\"one\")

        def value_of(choice: Choice[str]) -> str:
            match choice:
                case .Int(value): return value
                case .Eof: return \"\"

        def main(stdout: Stdout):
            choice: Choice[int] = .Int(1)
            maybe: Choice[int]? = .Eof
            many: list[Choice[int]] = [.Eof, .Int(value=2)]
            stdout.print(choice, maybe, many, first(), value_of(.Int(\"two\")), choice == .Eof)
    ";
    assert_eq!(with_enums(program), Vec::<String>::new());
}

const LOOKED_UP: &str = "
    from std.collections import SortedMap

    enum Paint:
        Red
        Blue

    enum Light:
        Red
        Green

    struct Signal:
        seconds: int

        def [](self, light: Light) -> int:
            return self.seconds if light == .Red else 0

        def []=(ref self, light: Light, seconds: u8):
            if light == .Red: self.seconds = int(seconds)

        def in(self, light: Light) -> bool:
            return light == .Red
";

/// What `held[key]` and `key in held` look up is of the type `held` is looked up by.
#[test]
fn what_its_looked_up_in_chooses_a_keys_type() {
    let program = "
        def main(stdout: Stdout):
            mut tins: dict[Paint, int] = {.Red: 2}
            tins[.Blue] = 5
            tins[.Blue] += 1
            stdout.print(tins[.Red], tins[Paint.Red], .Red in tins, .Blue not in tins)
            pairs: dict[(Paint, u8), str] = {(.Red, 1): \"top\"}
            stdout.print(pairs[(.Red, 1)], pairs[(Paint.Red, 1)], (.Blue, 1) in pairs)
            mut signal = Signal(seconds=3)
            signal[.Green] = 45
            stdout.print(signal[.Green], .Green in signal)
            floors: dict[u8, str] = {1: \"ground\"}
            stdout.print(floors[1], 1 in floors, 1 in {u8(1)})
            mut heights = SortedMap[u8, f32]()
            heights[7] = 21.5
            stdout.print(heights[7], 7 in heights)
    ";
    assert_eq!(
        problems(&format!("{}\n{}", crate::dedent(LOOKED_UP), crate::dedent(program))),
        Vec::<String>::new()
    );
}

/// A key too big for its size, or of a case the keys' enum doesn't have, is still refused.
#[test]
fn a_key_that_doesnt_fit_is_refused() {
    let program = "
        def main(stdout: Stdout):
            floors: dict[u8, str] = {1: \"ground\"}
            stdout.print(floors[300])
            tins: dict[Paint, int] = {.Red: 2}
            stdout.print(tins[.Green])
            stdout.print(tins[7])
    ";
    let found = problems(&format!("{}\n{}", crate::dedent(LOOKED_UP), crate::dedent(program)));
    let wanted = [
        "300 doesn't fit in u8 @ 300",
        "this is looked up by a Paint, not a Light @ .Green",
        "this is looked up by a Paint, not an int @ 7",
    ];
    assert_eq!(found, wanted);
}

/// A generic enum's case takes its types from where it goes, as a generic struct does, not only from
/// what it's given.
#[test]
fn a_generic_enums_case_takes_its_types_from_where_it_goes() {
    let program = "
        enum Choice[T]:
            Nil
            Picked(value: T)
            Many(values: list[T], other: T?)

        def first() -> Choice[u8]?:
            return .Picked(7)

        def is_nil(choice: Choice[int | str]) -> bool:
            return choice == .Nil

        def main(stdout: Stdout):
            small: Choice[u8] = .Many([1, 2], other=3)
            either: Choice[int | str] = .Picked(\"a\")
            optional: Choice[int?] = .Picked(None)
            step: Choice[(int) -> int] = .Picked(n => n + 1)
            stdout.print(small, either, optional, first(), is_nil(.Picked(1)))
            match step:
                case .Picked(value): stdout.print(value(1))
                case _: pass
    ";
    assert_eq!(problems(&crate::dedent(program)), Vec::<String>::new());
    let wrong = "
        enum Choice[T]:
            Nil
            Picked(value: T)

        def main(stdout: Stdout):
            small: Choice[u8] = .Picked(700)
            text: Choice[str] = .Picked(7)
            stdout.print(small, text)
    ";
    let wanted = ["700 doesn't fit in u8 @ 700", "`value` should be a str, but this is an int @ 7"];
    assert_eq!(problems(&crate::dedent(wrong)), wanted);
}
