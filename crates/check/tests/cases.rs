//! `case` with several patterns separated by `|`, and with an `if` guard. Each alternative
//! binds the same names with the same types, a guard is a bool that changes nothing, and
//! a guarded case never counts toward handling every case.

use crate::problems;

const SHAPES: &str = "
    enum Shape:
        Circle(radius: float)
        Square(side: float)
        Line(length: int)
        Point
";

fn with_shapes(code: &str) -> Vec<String> {
    problems(&format!("{}\n{}", crate::dedent(SHAPES), crate::dedent(code)))
}

#[test]
fn alternatives_and_guards_check() {
    let program = "
        def size(shape: Shape) -> float:
            match shape:
                case .Circle(r) | .Square(r) if r > 0.0:
                    return r
                case .Circle(_) | .Square(_):
                    return 0.0
                case .Line(n) if n > 0:
                    return float(n)
                case .Line(_) | .Point:
                    return 0.0

        def name(code: int?) -> str:
            match code:
                case 1 | 2:
                    return 'low'
                case n if n is not None:
                    return str(n + 1)
                case _:
                    return 'none'
    ";
    assert_eq!(with_shapes(program), Vec::<String>::new());
}

#[test]
fn every_alternative_binds_the_same_names() {
    let program = "
        def size(shape: Shape) -> int:
            match shape:
                case .Circle(r) | .Point:
                    return 1
                case .Square(side) | .Line(side):
                    return 2
                case _:
                    return 3
    ";
    assert_eq!(
        with_shapes(program),
        [
            "`r` is bound by only some of the alternatives of this `case` @ case .Circle(r) | .Point:\n           ",
            "`side` is a float in one alternative and an int in another @ case .Square(side) | .Line(side):\n           ",
        ]
    );
}

#[test]
fn a_guard_is_a_bool_that_changes_nothing() {
    let program = "
        def grow(ref sizes: list[int]) -> int?:
            sizes.append(1)
            return None

        def check(n: int, ref sizes: list[int]) -> int:
            match n:
                case 0 if n:
                    return 0
                case 1 if grow(ref sizes) is None:
                    return 1
                case _:
                    return 2
    ";
    assert_eq!(
        with_shapes(program),
        [
            "`if` needs a bool, but this is an int @ n",
            "a guard can't change anything, so it can't pass `ref` @ sizes",
        ]
    );
}

#[test]
fn a_guarded_case_handles_nothing() {
    let program = "
        def size(shape: Shape) -> int:
            match shape:
                case .Circle(r) if r > 1.0:
                    return 1
                case .Square(_) | .Line(_) | .Point:
                    return 2
    ";
    assert_eq!(with_shapes(program), ["this `match` doesn't handle `Shape.Circle` @ shape"]);
}

/// A `match` over what has no cases to list takes every value of it, or the program would stop at
/// one no case takes (fennec#2831): a bool needs both, and a number, text, a tuple or an optional
/// a case that takes anything. A guarded case covers nothing.
#[test]
fn a_match_on_a_bool_a_number_or_text_takes_every_value() {
    let refused = |subject: &str, ty: &str, cases: &str| {
        problems(&format!("def name(value: {ty}) -> str:\n    match {subject}:\n{cases}    return \"\"\n"))
    };
    let arm = |pattern: &str| format!("        case {pattern}:\n            return \"taken\"\n");
    assert_eq!(refused("value", "bool", &arm("True")), ["this `match` doesn't handle `False` @ value"]);
    assert_eq!(refused("value", "int", &arm("0")), ["this `match` doesn't handle every int @ value"]);
    assert_eq!(refused("value", "float", &arm("0.5")), ["this `match` doesn't handle every float @ value"]);
    assert_eq!(
        refused("value", "str", &format!("{}{}", arm("\"a\""), arm("other if len(other) > 3"))),
        ["this `match` doesn't handle every str @ value"]
    );
    assert_eq!(
        refused("value", "(int, int)", &arm("(low, high) if low < high")),
        ["this `match` doesn't handle every (int, int) @ value"]
    );
    assert_eq!(
        refused("value", "int?", &format!("{}{}", arm("None"), arm("3"))),
        ["this `match` doesn't handle every int? @ value"]
    );
    let none: [&str; 0] = [];
    assert_eq!(refused("value", "bool", &format!("{}{}", arm("True"), arm("False"))), none);
    assert_eq!(refused("value", "int", &format!("{}{}", arm("0"), arm("_"))), none);
    assert_eq!(refused("value", "(int, int)", &arm("(low, high)")), none);
    assert_eq!(refused("value", "int?", &format!("{}{}", arm("None"), arm("other"))), none);
    // A failure of a type parameter's type, taken whole.
    let generic = "def ran[T, E](make: () -> T fails E) -> str:\n    _ = make() except E():\n        return \"failed\"\n    return \"made\"\n";
    assert_eq!(problems(generic), none);
}

const NESTED: &str = "
enum Item:
    Potion(heals: int)
    Key

enum Event:
    Took(who: str, item: Item)
    Slept

struct Circle:
    lit: bool
";

/// What the check says of a `match` over a value of type `ty` with `cases`: what's left out, as it
/// would be written, and nothing when that's nothing.
fn left_out(ty: &str, cases: &[&str]) -> Vec<String> {
    let arms = format!("        case {}: 1\n", cases.join(": 1\n        case "));
    let program = format!("{NESTED}\ndef of(value: {ty}) -> int:\n    return match value:\n{arms}");
    let left = problems(&program);
    left.iter()
        .map(|said| {
            let left = said.strip_prefix("this `match` doesn't handle ").unwrap_or(said);
            left.trim_end_matches(" @ value").to_owned()
        })
        .collect()
}

/// The cases of a `match` count together, however deep they go: one for each way the parts of a
/// tuple, a case, an optional, a struct or a list can go takes every value, with no `case _:`.
#[test]
fn cases_count_together_however_deep_they_go() {
    let none: [&str; 0] = [];
    assert_eq!(left_out("(bool, bool)", &["(True, _)", "(False, True)", "(False, False)"]), none);
    assert_eq!(left_out("(bool, int)", &["(True, _)", "(_, other)"]), none);
    assert_eq!(left_out("Item?", &["None", ".Potion(_)", ".Key"]), none);
    assert_eq!(left_out("Event", &[".Took(_, .Potion(_))", ".Took(_, .Key)", ".Slept"]), none);
    assert_eq!(left_out("Event", &[".Took(item=.Potion(_)) | .Took(item=.Key)", ".Slept"]), none);
    assert_eq!(left_out("Circle", &["Circle(True)", "Circle(lit=False)"]), none);
    assert_eq!(left_out("(Circle | Item, bool)", &["(Circle(_), _)", "(Item(), True)", "(_, False)"]), none);
    assert_eq!(left_out("list[bool]", &["[]", "[True, *_]", "[False, *_]"]), none);
    assert_eq!(left_out("list[Item?]", &["[*_, None]", "[*_, .Key]", "[*_, .Potion(_)]", "[]"]), none);
}

/// With some way left out, the error writes the `case` for it, fields by name.
#[test]
fn what_the_cases_leave_out_is_said_as_a_case_would_write_it() {
    assert_eq!(left_out("(bool, bool)", &["(True, _)", "(False, True)"]), ["`(False, False)`"]);
    assert_eq!(left_out("Item?", &["None", ".Key"]), ["`.Potion`"]);
    assert_eq!(left_out("Event", &[".Took(_, .Key)", ".Slept"]), ["`Event.Took(item=.Potion)`"]);
    assert_eq!(left_out("Circle", &["Circle(True)"]), ["`Circle(lit=False)`"]);
    assert_eq!(left_out("(Circle | Item, bool)", &["(Circle(_), _)"]), ["`(Item(), _)`"]);
    assert_eq!(left_out("list[bool]", &["[]", "[True, *_]"]), ["`[False, *_]`"]);
    // A guarded case might not be taken, and a number has no end of values.
    assert_eq!(left_out("(bool, int)", &["(True, _)", "(False, 0)"]), ["`(False, _)`"]);
    assert_eq!(left_out("(int, int)", &["(0, _)", "(_, 0)"]), ["every (int, int)"]);
}

/// Cases over many parts at once are worked out where a few turns do it, and past that take a
/// bounded time and need a `case _:`.
#[test]
fn a_match_over_many_parts_is_checked_in_bounded_time() {
    let ty = format!("({})", ["bool"; 40].join(", "));
    let with = |given: &[(usize, &'static str)]| {
        let value = |part| given.iter().find(|(at, _)| *at == part).map_or("_", |(_, value)| value);
        format!("({})", (0..40).map(value).collect::<Vec<_>>().join(", "))
    };
    let left = |cases: &[String]| left_out(&ty, &cases.iter().map(String::as_str).collect::<Vec<_>>());
    let mut each: Vec<String> = (0..40).map(|at| with(&[(at, "True")])).collect();
    assert_eq!(left(&each), [format!("`({})`", ["False"; 40].join(", "))]);
    each.push(with(&[]));
    let none: [&str; 0] = [];
    assert_eq!(left(&each), none);
    let mut pairs: Vec<String> = (0..19).map(|at| with(&[(at, "True"), (at + 19, "True")])).collect();
    pairs.push(with(&[(39, "True")]));
    pairs.push(with(&[(39, "False")]));
    assert_eq!(left(&pairs), [format!("every {ty}")]);
    pairs.push("_".to_owned());
    assert_eq!(left(&pairs), none);
}
