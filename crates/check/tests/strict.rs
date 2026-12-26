//! Programs the checker can't fully type are mistakes, with a help line saying what to
//! write. Types still to be worked out, like the items of `[]`, are settled by how the
//! value is used later in the same function.

use fennec_check::Type;

use crate::{helps, in_main, in_main_after, list, optional, problems, returns};

#[test]
fn empty_collections_take_their_type_from_later_use() {
    let program = "
        mut names = []
        names.append('Ash')
        mut scores = {}
        scores['Ash'] = 3
        mut seen = set()
        seen.add(1)
        mut grid = []
        grid.append([1.5])
        stdout.print(names[0].upper(), scores['Ash'] + 1, len(seen), grid[0][0] * 2.0)
    ";
    assert_eq!(in_main(program), Vec::<String>::new());
    let program = "def f(n: int) -> list[str]:\n    if n > 0:\n        return []\n    return ['a']\n";
    assert_eq!(returns(program, "f"), Ok(list(Type::Str)));
    let program = "def take(items: list[int]):\n    pass\n\ndef main(stdout: Stdout):\n    take([])\n";
    assert_eq!(problems(program), Vec::<String>::new());
}

/// What a line needs of a type is asked of one that a later line works out too, as in a loop that
/// prints a list before it adds to it: each is refused as it is with the type written.
#[test]
fn a_type_worked_out_later_is_held_to_the_same() {
    let after = [
        ("[]", "list[() -> int]", "items.append(job)"),
        ("set()", "set[int]", "items.add(turn)"),
        ("{}", "dict[int, () -> int]", "items[turn] = job"),
        ("None", "(() -> int)?", "items = job"),
        ("{}", "dict[int, shared str]", "items[turn] = word"),
        ("[]", "list[int]", "items.append(turn)"),
    ];
    let before = [
        "stdout.print(items)",
        "text = f\"{items}\"",
        "same = items == items",
        "lock word: stdout.print(items)",
        "stdout.print(json.dumps(items))",
    ];
    for (made, ty, changes) in after {
        for reads in before {
            let program = |written: &str| {
                format!(
                    "from std import json\n\ndef job() -> int:\n    return 1\n\ndef main(stdout: Stdout):\n    \
                     shared word = \"a\"\n    mut items{written} = {made}\n    for turn in range(2):\n        \
                     {reads}\n        {changes}\n    stdout.print(word)\n"
                )
            };
            assert_eq!(problems(&program("")), problems(&program(&format!(": {ty}"))), "{reads} {changes}");
        }
    }
}

#[test]
fn empty_collections_nothing_settles_need_their_type_written() {
    assert_eq!(
        in_main("mut names = []\nstdout.print(len(names))\nscores = {}\nseen = set()"),
        [
            "can't tell what this empty list holds @ []",
            "can't tell what this empty dict holds @ {}",
            "can't tell what this empty set holds @ set()",
        ]
    );
    assert_eq!(
        helps("def main(stdout: Stdout):\n    mut names = []\n    stdout.print(names)\n"),
        ["write the type with the name, like `names: list[int] = []`"]
    );
    assert_eq!(
        in_main("names: list[str] = []\nscores: dict[str, int] = {}\nstdout.print(names, scores)"),
        Vec::<String>::new()
    );
    let program = "def empty():\n    []\n";
    assert_eq!(problems(program), ["can't tell what this empty list holds @ []"]);
}

#[test]
fn a_name_first_given_none_takes_its_type_from_what_it_is_given_later() {
    let program = "
        mut best = None
        for score in [3, 1]:
            if best is None or score > best:
                best = score
        stdout.print(best else 0)
    ";
    assert_eq!(in_main(program), Vec::<String>::new());
    assert_eq!(
        in_main("target = None\nstdout.print(target is None)"),
        ["can't tell what this holds when it isn't None @ target"]
    );
    assert_eq!(in_main("target: str? = None\nstdout.print(target is None)"), Vec::<String>::new());
}

#[test]
fn a_name_keeps_one_type() {
    assert_eq!(
        in_main("mut health = 100\nhealth = 'full'"),
        ["`health` holds an int, so it can't be given a str @ health"]
    );
    assert_eq!(
        in_main("mut ratio = 1\nratio = 0.5"),
        ["`ratio` holds an int, so it can't be given a float @ ratio"]
    );
    assert_eq!(
        in_main("mut best = None\nbest = 1\nstdout.print(best)\nbest = None\nstdout.print(best)"),
        Vec::<String>::new()
    );
    assert_eq!(
        in_main("mut items = [1]\nitems[0] = 'a'"),
        ["this should be an int, but this is a str @ \"a\""]
    );
}

#[test]
fn written_types_on_names_are_checked() {
    assert_eq!(in_main("count: int = 'many'"), ["`count` should be an int, but this is a str @ \"many\""]);
    assert_eq!(in_main("count = 1\ncount: int = 2"), ["`count` already exists @ count"]);
    assert_eq!(in_main("mut count: float = 1.0\ncount += 0.5\nstdout.print(count)"), Vec::<String>::new());
    assert_eq!(in_main("ratio: flot = 1.0"), ["`flot` isn't a type @ flot"]);
}

#[test]
fn values_from_several_places_have_to_fit_together() {
    assert_eq!(in_main("stdout.print([1, 'a'])"), ["this list mixes an int and a str @ [1, \"a\"]"]);
    assert_eq!(in_main("stdout.print({int(1), 2.5})"), ["this set mixes an int and a float @ {int(1), 2.5}"]);
    assert_eq!(
        in_main("stdout.print({'a': 1, 'b': 'c'})"),
        ["this dict's values mix an int and a str @ {\"a\": 1, \"b\": \"c\"}"]
    );
    assert_eq!(
        in_main("stdout.print(1 if True else 'a')"),
        ["the two sides of this `if` give an int and a str @ 1 if True else \"a\""]
    );
    assert_eq!(
        in_main("x = [1].index(1) else 'none'"),
        ["the two sides of this `else` give an int and a str @ [1].index(1) else \"none\""]
    );
    let program = "
        x = match 3:
            case 1: 'one'
            case _: 2
    ";
    assert_eq!(in_main(program).len(), 1);
    assert_eq!(
        helps("def main(stdout: Stdout):\n    stdout.print([int(1), 2.5])\n"),
        ["ints and floats don't mix: convert the int with `float(...)`"]
    );
}

#[test]
fn a_bare_return_says_the_last_line_gives_nothing() {
    let program = "
        def f(items: list[int]):
            if len(items) == 0:
                return
            items.index(1)
    ";
    assert_eq!(problems(program), ["this gives back an int?, and nothing uses it @ items.index(1)"]);
    assert_eq!(returns(&program.replace("items.index", "_ = items.index"), "f"), Ok(Type::Unit));
    let program = "
        error Oops:
            why: str

        def risky() -> int:
            fail Oops('x')

        def f(n: int):
            if n > 0:
                return
            risky()
    ";
    assert_eq!(problems(program), ["this can fail, but nothing handles it @ risky()"]);
    let program = "def f(n: int):\n    if n > 0:\n        return 1\n    stdout = 2\n";
    assert_eq!(problems(program), ["`f` returns an int and nothing @ def f(n: int)"]);
}

#[test]
fn comparisons_need_values_that_could_be_equal() {
    assert_eq!(
        in_main("stdout.print(1 == 'a', 'a' != 2.5)"),
        [
            "`==` compares an int with a str, which are never equal @ 1 == \"a\"",
            "`!=` compares a str with a float, which are never equal @ \"a\" != 2.5",
        ]
    );
    assert_eq!(
        in_main("stdout.print([1].index(1) == 1, [1] == [], (1, 'a') == (2, 'b'))"),
        Vec::<String>::new()
    );
    assert_eq!(
        in_main("stdout.print('a' < 1, [1] < [2], int(1) < 2.5)"),
        [
            "can't order a str and an int with `<` @ \"a\" < 1",
            "can't mix int and float in `<` @ int(1) < 2.5"
        ]
    );
    assert_eq!(
        in_main("stdout.print(1 in ['a'], 'a' in {'a': 1}, 2 in 3)"),
        [
            "can't look for an int in a list[str] @ 1 in [\"a\"]",
            "`in` looks inside a collection, but this is an int @ 2 in 3"
        ]
    );
}

#[test]
fn methods_of_built_in_values_check_their_arguments() {
    let program = "
        mut names = ['Ash']
        names.append(3)
        names.insert('first', 'Kit')
        names.extend(['a', 1])
        mut table = {'a': 1}
        table['b'] = 'two'
        stdout.print(table.get(1), 'a,b'.split(1), ','.join([1]))
        mut pool = Table[str]()
        id = pool.add('x')
        stdout.print(pool[0], pool[id].upper(), table[2])
    ";
    assert_eq!(
        in_main_after("from std.collections import Table", program),
        [
            "`append`'s argument should be a str, but this is an int @ 3",
            "`insert`'s argument should be an int, but this is a str @ \"first\"",
            "this list mixes a str and an int @ [\"a\", 1]",
            "this should be an int, but this is a str @ \"two\"",
            "`get`'s argument should be a str, but this is an int @ 1",
            "`split`'s argument should be a str, but this is an int @ 1",
            "`join`'s argument should be a list[str], but this is a list[int] @ [1]",
            "this is looked up by an Id[str], not an int @ 0",
            "this is looked up by a str, not an int @ 2",
        ]
    );
}

#[test]
fn builtins_check_what_they_are_given() {
    assert_eq!(
        in_main("stdout.print(sum(['a']), abs('a'), int([1]), range(1.5), round(1.5, 'a'))"),
        [
            "`sum` of `str` needs a starting value: sum(..., start=\"\") @ sum([\"a\"])",
            "a str has no method `abs` @ abs(\"a\")",
            "`int` converts a number, not a list[int] @ [1]",
            "`range`'s argument should be an int, but this is a float @ 1.5",
            "how many digits `round` keeps should be an int, but this is a str @ round(1.5, \"a\")",
        ]
    );
    // An f32 or a u8 is a number: it was told to pass one.
    for (made, call, ty) in [("f32(1.5)", "round(small, 1)", "an f32"), ("u8(3)", "round(small)", "a u8")] {
        let to_places = if made.starts_with("f32") { " to places" } else { "" };
        assert_eq!(
            in_main(&format!("small = {made}\nstdout.print({call})")),
            [format!("`round`{to_places} takes a float or an int, but this is {ty} @ {call}")]
        );
    }
    assert_eq!(
        in_main("stdout.print(copy(1, n=2))"),
        ["`copy` with fields copies a struct, but this is an int @ 1"]
    );
}

#[test]
fn arrow_functions_are_passed_straight_to_what_calls_them() {
    assert_eq!(
        in_main("double = n => n * 2\nstdout.print(double(2))"),
        ["can't tell the type of `n` @ n => n * 2"]
    );
    assert_eq!(in_main("stdout.print(sorted(['a'], key=name => len(name)))"), Vec::<String>::new());
}

#[test]
fn only_functions_can_be_called() {
    assert_eq!(in_main("n = 3\nstdout.print(n(1))"), ["an int can't be called @ n"]);
    assert_eq!(in_main("stdout.print(sum)"), ["`sum` can only be called @ sum"]);
}

#[test]
fn question_mark_passes_errors_up_not_none() {
    let program = "
        def find(n: int) -> str?:
            return None

        def f(n: int):
            name = find(n)?
            name.upper()

        def g(n: int):
            n?
    ";
    assert_eq!(
        problems(program),
        ["`?` needs a result, but this is a str? @ find(n)", "`?` needs a result, but this is an int @ n"]
    );
}

#[test]
fn tuples_are_indexed_and_sliced_with_numbers_written_out() {
    let program = "
        pair = (1, 'a')
        same = (1, 2)
        at = 1
        stdout.print(pair[at], pair[2], same[at] + 1, pair[1:] == ('a',))
        for item in pair:
            pass
        stdout.print(pair[at:])
    ";
    assert_eq!(
        in_main(program),
        [
            "a tuple whose items have different types needs its index written as a number @ at",
            "this tuple has 2 items, so there's no item 2 @ 2",
            "can't loop over a tuple whose items have different types @ pair",
            "a tuple's slice needs its positions written as numbers @ pair[at:]",
        ]
    );
    assert_eq!(
        in_main("for item in ():\n            stdout.print(item)"),
        ["there's nothing in `()` to loop over @ ()"]
    );
}

#[test]
fn several_errors_make_one_of_them() {
    let program = "
        error NotFound:
            name: str

        error TooWeak:
            level: int

        def challenge(level: int, name: str):
            if name == '':
                fail NotFound(name)
            if level < 3:
                fail TooWeak(level)
            name

        def main(stdout: Stdout):
            name = challenge(1, 'Kit') except why:
                case NotFound(missing):
                    stdout.print(missing)
                    return
                case TooWeak(level):
                    stdout.print(level + 1)
                    return
            stdout.print(name)
            assert challenge(1, '') fails TooWeak(level=1)
    ";
    let both = Type::Errors(vec!["NotFound".to_owned(), "TooWeak".to_owned()]);
    assert_eq!(returns(program, "challenge"), Ok(crate::result(Type::Str, both)));
}

#[test]
fn fields_need_a_type_their_default_shows() {
    let program = "
        struct Player:
            weapon = None
            items = []
            score = 0

        def main(stdout: Stdout):
            stdout.print(Player().score)
    ";
    assert_eq!(
        problems(program),
        [
            "can't tell the type of `weapon` from its default @ None",
            "can't tell the type of `items` from its default @ []"
        ]
    );
    assert_eq!(
        helps(program),
        ["write its type, like `weapon: Enemy? = None`", "write its type, like `items: list[int] = []`"]
    );
}

#[test]
fn enum_fields_are_reached_through_match() {
    let declarations = "enum Shape:\n    Circle(radius: float)\n    Square(side: float)\n";
    assert_eq!(
        in_main_after(declarations, "shape = Shape.Circle(1.0)\nstdout.print(shape.radius)"),
        ["`Shape` is an enum, so its fields depend on its case @ shape.radius"]
    );
}

#[test]
fn types_are_not_values() {
    let declarations = "from std.collections import Table\n\nstruct Enemy:\n    health = 100\n";
    assert_eq!(in_main_after(declarations, "kind = Enemy"), ["`Enemy` is a type, not a value @ Enemy"]);
    assert_eq!(
        in_main_after(declarations, "pool = Table[Enemy]\nempty = Table()"),
        [
            "`Table[...]` is a type, not a value @ Table[Enemy]",
            "`Table` is made with its item's type and nothing else @ Table()"
        ]
    );
    assert_eq!(in_main("optional = [1].index(1)\nstdout.print(optional)"), Vec::<String>::new());
    let _ = optional(Type::Int);
}

#[test]
fn functions_that_call_each_other_share_their_errors() {
    let program = "
        error TooLow:
            n: int

        error TooHigh:
            n: int

        def even(n: int) -> bool:
            if n < 0:
                fail TooLow(n)
            if n == 0:
                return True
            return odd(n - 1)?

        def odd(n: int) -> bool:
            if n > 100:
                fail TooHigh(n)
            if n == 0:
                return False
            return even(n - 1)?

        def check(n: int) -> bool:
            return even(n)?
    ";
    let both = Type::Errors(vec!["TooHigh".to_owned(), "TooLow".to_owned()]);
    for function in ["even", "odd", "check"] {
        assert_eq!(returns(program, function), Ok(crate::result(Type::Bool, both.clone())), "{function}");
    }
}

#[test]
fn a_function_with_no_arrow_gives_back_nothing_even_when_it_calls_itself() {
    let program = "
        def countdown(stdout: Stdout, n: int):
            if n > 0:
                stdout.print(n)
                countdown(stdout, n - 1)
    ";
    assert_eq!(returns(program, "countdown"), Ok(Type::Unit));
}

#[test]
fn tuple_slices_can_count_from_the_end() {
    let program = "def f():\n    (1, 'a', 2.5)[-2:]\n";
    assert_eq!(returns(program, "f"), Ok(Type::Tuple(vec![Type::Str, Type::Float])));
}

/// A struct with one field, its default and its rule, and a constant for the rule to read.
fn field_problems(default: &str, rule: &str) -> Vec<String> {
    problems(&format!(
        "LIMIT = 5\n\nstruct S:\n    x = {default} where {rule}\n    other = 0\n\ndef main():\n    pass\n"
    ))
}

#[test]
fn a_default_is_held_to_its_rule_while_compiling() {
    let broken = [
        ("1", "x == 2"),
        ("1", "x != 1"),
        ("1", "x < 1"),
        ("1", "x <= 0"),
        ("1", "x > 1"),
        ("1", "x >= 2"),
        ("1", "x + 1 == 1"),
        ("1", "x - 1 == 1"),
        ("2", "x * 2 == 2"),
        ("-1", "x >= 0"),
        ("1.5", "x > 2.0"),
        ("-1.5", "x > 0.0"),
        ("True", "not x"),
        ("True", "x and False"),
        ("False", "x or False"),
        ("False", "x"),
        ("\"a\"", "x == \"b\""),
    ];
    for (default, rule) in broken {
        assert_eq!(
            field_problems(default, rule),
            [format!("this default breaks the `where` rule on `S.x` @ {default}")],
            "{default} where {rule}"
        );
    }
    let holds = [
        ("1", "x == 1"),
        ("1", "x != 2"),
        ("1", "x < 2"),
        ("1", "x <= 1"),
        ("1", "x > 0"),
        ("1", "x >= 1"),
        ("1", "x + 1 == 2"),
        ("1", "x - 1 == 0"),
        ("2", "x * 2 == 4"),
        ("-1", "x < 0"),
        ("1.5", "x > 1.0"),
        ("-1.5", "x < 0.0"),
        ("True", "x"),
        ("False", "not x"),
        ("True", "x and True"),
        ("False", "x or True"),
        ("\"a\"", "x == \"a\""),
    ];
    for (default, rule) in holds {
        assert_eq!(field_problems(default, rule), Vec::<String>::new(), "{default} where {rule}");
    }
}

#[test]
fn a_rule_can_read_a_constant_but_not_another_field() {
    assert_eq!(field_problems("1", "x < LIMIT"), Vec::<String>::new());
    assert_eq!(field_problems("9", "x < LIMIT"), Vec::<String>::new(), "a constant isn't worked out here");
    assert_eq!(field_problems("1", "x < other"), ["the `where` rule on `x` can't look at `other` @ other"]);
}

#[test]
fn an_f_string_format_must_exist_and_fit_its_value() {
    let program = "
        n = 1234
        x = 2.5
        name = 'Ash'
        stdout.print(f'{n:,} {n:d} {n:,d} {n:.2f} {n:.1} {x:.2f} {x:,.1f} {x:f} {x:,} {name:} {n}')
    ";
    assert_eq!(in_main(program), Vec::<String>::new());
    let program = "
        n = 12
        x = 2.5
        name = 'Ash'
        stdout.print(f'{n:02x}')
        stdout.print(f'{x:.f}')
        stdout.print(f'{n:f}')
        stdout.print(f'{n:.2d}')
        stdout.print(f'{x:d}')
        stdout.print(f'{name:,}')
    ";
    assert_eq!(
        in_main(program),
        [
            "Fennec has no format `02x` @ n",
            "`.f` needs a number after `.` @ x",
            "the format `f` doesn't apply to an int @ n",
            "the format `.2d` doesn't apply to an int @ n",
            "the format `d` doesn't apply to a float @ x",
            "the format `,` doesn't apply to a str @ name",
        ]
    );
    assert_eq!(
        helps("def main(stdout: Stdout):\n    x = 2.5\n    stdout.print(f'{x:d}')\n"),
        ["show it with no decimal places with `.0f`, or round it to an int with `round(x)`"]
    );
}

/// A format can start with a width, which anything shown takes: a side, a character that fills it,
/// or zeros before a number, and then the rest of the format.
#[test]
fn a_format_can_start_with_a_width() {
    let program = "def main(stdout: Stdout):\n    n = 7\n    x = 2.5\n    stdout.print(f'{n:>6}{n:<6}{n:^6}{n:02}{n:6}{x:08.2f}{x:*^10}{n:>12,}{x:>9.1f}')\n    stdout.print(f'{[n]:>9}{True:<6}{None:4}{(n, x):-^20}')\n";
    assert_eq!(problems(program), Vec::<String>::new());
    let wrong = |spec: &str| {
        let program = format!(
            "def main(stdout: Stdout):\n    n = 7\n    name = 'Ash'\n    stdout.print(f'{{{spec}}}')\n"
        );
        [problems(&program), helps(&program)].concat()
    };
    for (spec, said, help) in [
        (
            "n:0",
            "a width is from 1 to 9999 characters, not 0 @ n",
            "write how many characters it takes at least, as `{name:<12}`",
        ),
        (
            "n:<10000",
            "a width is from 1 to 9999 characters, not 10000 @ n",
            "write how many characters it takes at least, as `{name:<12}`",
        ),
        (
            "n:>05",
            "a `0` before the width already says which side the zeros go @ n",
            "write `{n:05}` for zeros after the sign, or `{n:0>5}` before it",
        ),
        (
            "n:09,",
            "zeros and thousands separators don't go together @ n",
            "fill with spaces, as `{n:9,}`, or drop the `,`",
        ),
        (
            "name:05",
            "zeros go before a number, and this is a str @ name",
            "say the side to fill with them, as `{text:0>5}`",
        ),
        (
            "name:<{n}",
            "a format is written out, with no `{}` in it @ name",
            "for a width that's worked out, pad the text, as `{str(value).rjust(width)}`, or `ljust` or `center`",
        ),
        (
            "name:<9.2f",
            "the format `<9.2f` doesn't apply to a str @ name",
            "drop the format, or read the text as a number first, as `{float.parse(text)?:.2f}`",
        ),
        (
            "n:x",
            "Fennec has no format `x` @ n",
            "a format is an optional width, as `<12`, `>8` or `02`, then `,` for thousands separators, then `.N` for N decimal places, then `f` or `d`: like `{name:<12}`, `{x:>8.2f}` or `{n:,}`",
        ),
        ("n:.1%", "Fennec has no format `.1%` @ n", "a percent is worked out, as `{share * 100:.1f}%`"),
    ] {
        assert_eq!(wrong(spec), [said, help], "{spec}");
    }
}
