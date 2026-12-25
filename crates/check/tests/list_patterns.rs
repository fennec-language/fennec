//! `case ["go", way]:`, a list matched by its items: what each item's pattern is checked against,
//! which cases take every list between them, and what it says of a value that isn't a list.

use crate::{helps, problems};

const NONE: [&str; 0] = [];

fn with_shown(program: &str) -> String {
    format!("def shown[T](value: T): pass\n\n{}", crate::dedent(program))
}

#[test]
fn each_item_is_checked_against_its_own_pattern() {
    let program = "
        enum Step:
            Go(way: str)
            Stop

        struct Box:
            items: list[int]

        def told(words: list[str], steps: list[Step], pairs: list[(int, str)], rows: list[list[int]]) -> int:
            match words:
                case ['go', way] | ['walk', way]: shown(way.upper())
                case [first, *rest] if len(rest) > 1: shown((first.upper(), rest[0].upper()))
                case _: pass
            match steps:
                case [.Go(way), .Stop, *_]: shown(way.upper())
                case _: pass
            match pairs:
                case [(count, name), *_]: return count + len(name)
                case _: pass
            match rows:
                case [[1, second], [*all]]: return second + len(all)
                case _: return 0

        def held(boxes: list[Box], maybe: list[int]?, either: int | list[int]) -> int:
            match maybe:
                case None: pass
                case [count]: return count + 1
                case _: pass
            match either:
                case [count, *_]: return count + 1
                case _: pass
            match boxes:
                case [Box(items=[count])]: return count + 1
                case _: return 0
    ";
    assert_eq!(problems(&with_shown(program)), NONE);
    let wrong = "
        def told(words: list[str]) -> int:
            match words:
                case [1, way]: return 1
                case [way]: return way
                case [_, *rest]: return rest
                case _: return 0
    ";
    assert_eq!(
        problems(&with_shown(wrong)),
        [
            "this case can't match: the value is a str, and this is an int @ 1",
            "`told` returns an int, but this is a str @ way",
            "`told` returns an int, but this is a list[str] @ rest",
        ]
    );
}

/// The lists the cases leave out, by how long they are and by what their items hold.
#[test]
fn the_cases_take_every_list_or_its_an_error() {
    // Each is a `match` of its own, its cases with a `;` between them.
    let matched = |subject: &str, matches: &[&str]| {
        let mut program =
            "enum Light:\n    Red\n    Green\n\ndef f(lights: list[Light], flags: list[bool]):\n".to_owned();
        for cases in matches {
            let cases = cases.replace("; ", ": pass\n        case ");
            program.extend(["    match ", subject, ":\n        case ", &cases, ": pass\n"]);
        }
        problems(&program).len()
    };
    let lights = [
        "[]; [first, *rest]",
        "[*all]",
        "[*_, last]; []",
        "[]; [_]; [_, _, *_]",
        "[]; [.Red, *_]; [.Green, *_]",
        "[]; [*_, .Red]; [*_, .Green]",
        "[] | [_, *_]",
    ];
    assert_eq!(matched("lights", &lights), 0);
    let flags = ["[]; [True]; [False]; [_, *_, _]", "[]; [True, *_]; [*_, False]; [False, *_]", "[_, *_]; _"];
    assert_eq!(matched("flags", &flags), 0);
    let some_left = [
        "[first, *rest]",
        "[]",
        "[]; [_]; [_, _]",
        "[]; [_, _, *_]",
        "[]; [.Red, *_]",
        "[]; [_, *rest] if len(rest) > 1",
        "[]; [.Red, *_]; [*_, .Green]",
    ];
    assert_eq!(matched("lights", &some_left), some_left.len());
    assert_eq!(
        problems("def f(words: list[str]) -> int:\n    match words:\n        case [_, *_]: return 1\n"),
        ["this `match` doesn't handle `[]` @ words"]
    );
}

#[test]
fn a_value_that_isnt_a_list_says_what_to_write() {
    let program = "
        def told(words: list[str], ends: (int, int), args: Args, both: list[int] | list[str], cells: array[int, 2], text: str) -> int:
            match words:
                case (first, second): return 1
                case _: pass
            match ends:
                case [low, high]: return 1
                case _: pass
            match args:
                case ['go']: return 1
                case _: pass
            match both:
                case [_]: return 1
                case _: pass
            match cells:
                case [_, _]: return 1
                case _: pass
            match text:
                case [letter, *_]: return 1
                case _: return 0
    ";
    let list = |of: &str| format!("this pattern is a list's items, but the value is {of}");
    let said: Vec<String> = problems(&with_shown(program))
        .iter()
        .filter_map(|said| Some(said.split_once(" @ ")?.0.to_owned()))
        .collect();
    assert_eq!(
        said,
        [
            "this pattern is a tuple, but the value is a list[str]".to_owned(),
            list("a (int, int)"),
            list("an Args"),
            list("a list[int] | list[str]"),
            list("an array[int, 2]"),
            list("a str"),
        ]
    );
    assert_eq!(
        helps(&with_shown(program)),
        [
            "write a list's items in square brackets, as `case [first, second]:`",
            "write a tuple's items in round brackets, as `case (first, second):`",
            "make a list of the arguments first, as `match list(args):`",
            "it can be more than one kind of list, which a `case` can't tell apart",
            "read an array's items by their places, as `cells[0]`",
            "match it with one name, as `case value:`, or a value, as `case 3:`",
        ]
    );
}

#[test]
fn an_item_isnt_changed_through_its_name() {
    let program = "
        def f(ref counts: list[int]):
            match counts:
                case [ref first, *_]: first += 1
                case _: pass
    ";
    let said = problems(program);
    assert_eq!(said.len(), 1, "{said:?}");
    assert!(said.iter().all(|said| said.starts_with("`ref` names a field of the case it's in @ case [ref")));
    assert_eq!(helps(program), ["change a list's item by its place, as `items[0] = value`"]);
}

/// A union with a list in it takes a case for each of its other types, and cases for every list.
#[test]
fn the_list_in_a_union_takes_cases_for_every_length() {
    let matched = |cases: &str| {
        let program = format!(
            "
            struct Walker:
                steps: int

            def f(held: Walker | list[str]) -> int:
                match held:
                    case Walker(steps): return steps
                    {cases}
            "
        );
        problems(&program)
    };
    assert_eq!(
        matched("case []: return 0\n                    case [_, *rest]: return len(rest)"),
        Vec::<String>::new()
    );
    assert_eq!(matched("case [_, *rest]: return len(rest)"), ["this `match` doesn't handle `[]` @ held"]);
    assert_eq!(matched("case Walker(3): return 1"), ["this `match` doesn't handle `list[str]` @ held"]);
}
