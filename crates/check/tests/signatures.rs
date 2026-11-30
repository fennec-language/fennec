//! The signature table: parameter types, inferred return types, and functions that call
//! themselves.

use fennec_check::{ParamType, Type};

use crate::{check, helps, list, named, optional, problems, result, returns};

#[test]
fn return_types_come_from_the_last_expression_and_returns() {
    let cases = [
        ("def f(n: int) -> int:\n    return n * 2\n", Type::Int),
        ("def f(n: int) -> float:\n    return n / 2\n", Type::Float),
        ("def f(n: int) -> str:\n    return f'{n}'\n", Type::Str),
        ("def f(n: int) -> bool:\n    return n > 1\n", Type::Bool),
        ("def f(n: int):\n    x = n\n", Type::Unit),
        ("def f(n: int):\n    pass\n", Type::Unit),
        ("def f(n: int) -> list[int]:\n    return [n]\n", list(Type::Int)),
        ("def f(n: int) -> (int, str):\n    return (n, 'a')\n", Type::Tuple(vec![Type::Int, Type::Str])),
        (
            "def f(n: int) -> dict[int, str]:\n    return {n: 'a'}\n",
            Type::Dict(Box::new(Type::Int), Box::new(Type::Str)),
        ),
        ("def f(n: int) -> set[int]:\n    return {n}\n", Type::Set(Box::new(Type::Int))),
        ("def f(n: int) -> int:\n    if n > 0:\n        return n\n    return 0\n", Type::Int),
        ("def f(n: int) -> int?:\n    if n > 0:\n        return n\n    return None\n", optional(Type::Int)),
        ("def f(n: int) -> int?:\n    if n > 0:\n        return None\n    return n\n", optional(Type::Int)),
        (
            "def f(n: int) -> str:\n    if n > 0:\n        return 'a'\n    else:\n        return 'b'\n",
            Type::Str,
        ),
        ("def f(n: int):\n    if n > 0:\n        'a'\n", Type::Unit),
        ("def f(n: int) -> int:\n    while True:\n        return n\n", Type::Int),
        (
            "def f(n: int) -> str:\n    while True:\n        if n > 0:\n            break\n    return 'done'\n",
            Type::Str,
        ),
        ("def f(n: int) -> Iterator[int]:\n    for i in [n]:\n        yield i\n", Type::iterator(Type::Int)),
        ("def f(n: float) -> float:\n    return n * 1.0\n", Type::Float),
        ("def f(n: int) -> list[int]:\n    return [n] + [n]\n", list(Type::Int)),
        ("def f(n: int) -> str?:\n    return 'x' if n > 0 else None\n", optional(Type::Str)),
        ("def f(n: int) -> int:\n    x = [1].index(n)\n    return x else 0\n", Type::Int),
        ("def f(n: int) -> list[list[int]]:\n    return [[n], [n]]\n", list(list(Type::Int))),
        (
            "def f(n: int) -> list[(int, str?)]:\n    return [(n, 'a'), (n, None)]\n",
            list(Type::Tuple(vec![Type::Int, optional(Type::Str)])),
        ),
        ("def f(n: int) -> list[set[int]]:\n    return [{n}, {n}]\n", list(Type::Set(Box::new(Type::Int)))),
        (
            "def f(n: int) -> list[dict[int, int]]:\n    return [{n: n}, {n: n}]\n",
            list(Type::Dict(Box::new(Type::Int), Box::new(Type::Int))),
        ),
        ("def f(n: int) -> list[None]:\n    return [None, None]\n", list(Type::None)),
        (
            "def f(n: int) -> list[int?]:\n    return [[1].index(n), [1].index(n), None]\n",
            list(optional(Type::Int)),
        ),
        (
            "def f(n: int) -> str:\n    match n:\n        case 1: return 'a'\n        case _: return 'b'\n",
            Type::Str,
        ),
    ];
    for (program, expected) in cases {
        assert_eq!(returns(program, "f"), Ok(expected), "{program}");
    }
}

#[test]
fn return_types_that_cannot_be_told_are_reported() {
    let cases = [
        ("def f(n: int):\n    []\n", "can't tell what this empty list holds @ []"),
        (
            "def f(n: int):\n    if n > 0:\n        return n\n    'a'\n",
            "`f` returns an int and a str @ def f(n: int)",
        ),
        (
            "def f(n: int):\n    [(n, n), (n,)]\n",
            "this list mixes a (int, int) and a (int,) @ [(n, n), (n,)]",
        ),
        ("def f(n: int):\n    [[n], 'a']\n", "this list mixes a list[int] and a str @ [[n], \"a\"]"),
        (
            "def f(n: int):\n    for i in [n]:\n        return 1\n",
            "`f` returns an int and nothing @ def f(n: int)",
        ),
    ];
    for (program, expected) in cases {
        assert_eq!(problems(program), [expected], "{program}");
    }
}

#[test]
fn functions_that_can_fail_return_results() {
    let program = "
        error Oops:
            why: str

        error Other:
            why: str

        def a(n: int) -> int fails Oops:
            if n > 1:
                fail Oops('big')
            return n

        def b(n: int) -> int fails Oops | Other:
            x = a(n)?
            if x > 2:
                fail Other('x')
            return x

        def c(n: int) -> int fails Oops:
            return a(n)? + 1

        def d(n: int) -> int fails Oops:
            return a(n)?

        def e(n: int) -> int fails Oops:
            return a(n)?

        def g(n: int) fails Oops:
            fail Oops('always')
    ";
    let oops = named("Oops");
    assert_eq!(returns(program, "a"), Ok(result(Type::Int, oops.clone())));
    let both = Type::Errors(vec!["Oops".to_owned(), "Other".to_owned()]);
    assert_eq!(returns(program, "b"), Ok(result(Type::Int, both)));
    assert_eq!(returns(program, "c"), Ok(result(Type::Int, oops.clone())));
    assert_eq!(returns(program, "d"), Ok(result(Type::Int, oops.clone())));
    assert_eq!(returns(program, "e"), Ok(result(Type::Int, oops.clone())));
    assert_eq!(returns(program, "g"), Ok(result(Type::Unit, oops)));
    let signatures = check(program).unwrap();
    assert!(signatures.get("a").unwrap().can_fail);
    assert!(signatures.get("d").unwrap().can_fail);
}

#[test]
fn signatures_cover_methods_nested_functions_and_the_standard_library() {
    let program = "
        struct Enemy:
            health = 100

            def take_damage(ref self, amount: int):
                self.health -= amount

            def at(health: int) -> Enemy:
                return Enemy(health=health)

        def outer(start: int) -> int:
            def inner(n: int) -> int:
                return n + start
            return inner(1)

        def countdown(n: int) -> Iterator[int]:
            yield n
    ";
    let signatures = check(program).unwrap();
    let take_damage = signatures.get("Enemy.take_damage").unwrap();
    assert_eq!(
        take_damage.params,
        [
            ParamType { name: "self".to_owned(), ty: named("Enemy"), is_mut: true, default: None },
            ParamType { name: "amount".to_owned(), ty: Type::Int, is_mut: false, default: None },
        ]
    );
    assert_eq!(take_damage.returns, Type::Unit);
    assert_eq!(signatures.get("Enemy.at").unwrap().returns, named("Enemy"));
    assert_eq!(signatures.get("outer.inner").unwrap().returns, Type::Int);
    assert_eq!(signatures.get("outer").unwrap().returns, Type::Int);
    assert!(signatures.get("countdown").unwrap().generator);
    assert_eq!(signatures.get("Vec3.length").unwrap().returns, Type::Sized(fennec_check::Num::F32));
    assert_eq!(signatures.get("Vec3.zero").unwrap().returns, named("Vec3"));
    assert!(signatures.get("missing").is_none());
    let names: Vec<&str> = signatures.iter().map(|(name, _)| name).collect();
    assert!(names.contains(&"outer.inner") && names.contains(&"Vec3.+"), "{names:?}");
    let mut sorted = names.clone();
    sorted.sort_unstable();
    assert_eq!(names, sorted);
}

#[test]
fn written_types_resolve() {
    let program = "
        from std.collections import Id, Table
        from std.layout import SoaList
        from std.path import Path

        struct Thing:
            n = 1

        type Things = list[Thing]
        type Loop = Loop

        def f(a: int?, b: list[str], c: set[int], d: dict[str, int], e: (int, str), g: Id[Thing], h: Table[Thing], i: Path, j: Things, m: SoaList[Thing], n: None, o: bool, p: float, q: Fs):
            pass
    ";
    let signatures = check(program).map_err(|problems| problems.join("; ")).unwrap();
    let types: Vec<Type> = signatures.get("f").unwrap().params.iter().map(|param| param.ty.clone()).collect();
    assert_eq!(
        types,
        [
            optional(Type::Int),
            list(Type::Str),
            Type::Set(Box::new(Type::Int)),
            Type::Dict(Box::new(Type::Str), Box::new(Type::Int)),
            Type::Tuple(vec![Type::Int, Type::Str]),
            Type::Id(Box::new(named("Thing"))),
            Type::Table(Box::new(named("Thing"))),
            named("Path"),
            list(named("Thing")),
            list(named("Thing")),
            Type::None,
            Type::Bool,
            Type::Float,
            named("Fs"),
        ]
    );
}

#[test]
fn written_types_have_to_mean_something() {
    let program = "
        type Loop = Loop

        interface Shape:
            def area(self) -> f16

        def f(k: T, l: Loop, r: list, d: dict[str], s: str[int], u: Enemy?) -> String:
            pass

        def g[T: Thing](t: T):
            pass
    ";
    assert_eq!(
        problems(program),
        [
            "the type alias `Loop` refers to itself @ Loop",
            "`f16` isn't a type @ f16",
            "`T` isn't a type @ T",
            "`list` needs 1 type in brackets @ list",
            "`dict` needs 2 types in brackets @ dict[str]",
            "`str` doesn't take types in brackets @ str[int]",
            "`Enemy` isn't a type @ Enemy?",
            "`String` isn't a type @ String",
            "`Thing` isn't an interface @ Thing",
        ]
    );
    assert_eq!(
        helps("def f(a: double, b: string, c: List[int], d: Optional[int], e: Enemy):\n    pass\n"),
        [
            "write `float`, or `f32` for 32 bits",
            "write `str`",
            "write `list`",
            "write `?` after the type, like `Enemy?`",
            "declare it, like `struct Enemy:`, or check the spelling",
        ]
    );
}

#[test]
fn field_types_come_from_their_types_or_defaults() {
    let program = "
        struct Config:
            volume = 0.8
            fullscreen = False
            levels = ['intro']
            weapon = None
            later = Config.make
            count: int = 'wrong'

            def make() -> Config:
                Config()

        def main(stdout: Stdout):
            c = Config()
            stdout.print(c.volume + 1, c.fullscreen + 1, c.levels[0] + 1, c.weapon + 1, c.later.volume + 1.0)
    ";
    assert_eq!(
        problems(program),
        [
            "can't tell the type of `weapon` from its default @ None",
            "`count` should be an int, but this is a str @ 'wrong'".replace('\'', "\"").as_str(),
            "can't mix int and float in `+` @ c.volume + 1",
            "can't use `+` on a bool and an int @ c.fullscreen + 1",
            "can't use `+` on a str and an int @ c.levels[0] + 1",
        ]
    );
}

#[test]
fn recursive_functions_give_back_what_their_arrow_says() {
    // `fib` leaves its return type out on purpose, as that's what's refused.
    let program = "
        def fib(n: int):
            if n < 2:
                return n
            fib(n - 1) + fib(n - 2)
    ";
    assert_eq!(
        problems(program),
        ["`fib` gives back an int, so its return type has to be written @ def fib(n: int)"]
    );
    let program = "
        def fact(n: int) -> int:
            return 1 if n <= 1 else n * fact(n - 1)
    ";
    assert_eq!(returns(program, "fact"), Ok(Type::Int));
    // No arrow means it gives back nothing, which needs nothing written.
    let program = "
        def walk(ref items: list[int], label: str?):
            walk(ref items, label)

        def outer():
            def inner(n: int):
                inner(n)
            inner(1)
    ";
    assert_eq!(returns(program, "walk"), Ok(Type::Unit));
    assert_eq!(returns(program, "outer.inner"), Ok(Type::Unit));
}

#[test]
fn written_return_types_are_checked() {
    let program = "
        def a(n: int) -> str:
            if n > 0:
                return n
            return 'ok'

        def b(n: int) -> int:
            return [1].index(n)

        def c(n: int) -> int?:
            if n > 0:
                return None
            return n

        def d(n: int) -> int:
            if n > 0:
                return n
            while True:
                pass

        def e(n: int) -> int:
            for i in [n]:
                yield 'x'
    ";
    assert_eq!(
        problems(program),
        ["`a` returns a str, but this is an int @ n", "this might be None @ [1].index(n)",]
    );
    assert_eq!(helps("def a(n: int) -> str:\n    return n\n"), ["return a str, or change the return type"]);
}

#[test]
fn a_clean_program_has_no_problems() {
    let program = "
        struct Enemy:
            health = 100

        def main(stdout: Stdout):
            stdout.print(Enemy().health)
    ";
    assert!(check(program).is_ok());
}

#[test]
fn values_from_several_places_combine() {
    let cases =
        [("def f(n: int) -> list[list[int?]]:\n    return [[n], [None]]\n", list(list(optional(Type::Int))))];
    for (program, expected) in cases {
        assert_eq!(returns(program, "f"), Ok(expected), "{program}");
    }
    let program = "
        error Oops:
            why: str

        error Other:
            why: str

        def a(n: int) -> int fails Oops:
            if n > 1:
                fail Oops('x')
            return n

        def b(n: int) -> int? fails Other:
            if n > 1:
                fail Other('x')
            return [1].index(n)

        def c(n: int) -> int? fails Oops | Other:
            if n > 0:
                return a(n)?
            return b(n)?

        def d(n: int) -> int fails Oops:
            if n > 1:
                fail Oops('x')
            return a(n)?
    ";
    let both = Type::Errors(vec!["Oops".to_owned(), "Other".to_owned()]);
    assert_eq!(returns(program, "c"), Ok(result(optional(Type::Int), both)));
    assert_eq!(returns(program, "d"), Ok(result(Type::Int, named("Oops"))));
}

#[test]
fn failing_inside_a_match_or_with_context_counts() {
    let program = "
        error Oops:
            why: str

        error Unreadable:
            path: str

        def a(n: int) -> int fails Oops:
            match n:
                case 1: fail Oops('one')
                case _: return n

        def b(fs: Fs, path: str) -> str fails Unreadable:
            return fs.read_text(path)? from Unreadable(path)
    ";
    assert_eq!(returns(program, "a"), Ok(result(Type::Int, named("Oops"))));
    assert_eq!(returns(program, "b"), Ok(result(Type::Str, named("Unreadable"))));
}

#[test]
fn loops_that_break_out_of_blocks_still_end() {
    let cases = [
        "def f(n: int) -> str:\n    while True:\n        with n as held:\n            break\n    return 'done'\n",
        "def f(n: int) -> str:\n    while True:\n        match n:\n            case _: break\n    return 'done'\n",
    ];
    for program in cases {
        assert_eq!(returns(program, "f"), Ok(Type::Str), "{program}");
    }
}

#[test]
fn only_the_value_a_function_ends_with_is_checked_against_its_return_type() {
    let program = "
        error Oops:
            why: str

        def risky(n: int) -> int fails Oops:
            if n > 1:
                fail Oops('x')
            n

        def a() -> int:
            return 1

        def b(n: int) -> str:
            yield n
            return n

        def c(n: int) -> int:
            return risky(n)

        def d(n: int) -> int fails Oops:
            x = risky(n)?
            return risky(x)?
    ";
    assert_eq!(problems(program), ["this is the result of something that can fail @ risky(n)"]);
}
