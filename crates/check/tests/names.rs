//! Unknown names, with hints for habits from other languages, and where names exist.

use crate::{found_in, helps, in_main, problems, problems_as_written};

#[test]
fn unknown_names_are_reported_where_they_are_used() {
    assert_eq!(in_main("stdout.print(score)"), ["`score` doesn't exist @ score"]);
    assert_eq!(in_main("total = count + 1"), ["`count` doesn't exist @ count"]);
}

#[test]
fn habits_from_other_languages_get_a_hint() {
    let hints = [
        (
            "print(1)",
            "a function reaches outside itself only through what's in its signature: write `stdout.print(...)`",
        ),
        (
            "console",
            "a function reaches outside itself only through what's in its signature: write `stdout.print(...)`",
        ),
        ("x = true", "write `True` or `False`"),
        ("x = false", "write `True` or `False`"),
        ("x = null", "write `None`"),
        ("x = nil", "write `None`"),
        ("x = none", "write `None`"),
        ("x = undefined", "write `None`"),
        ("x = this", "write `self`, which a method names as its first parameter"),
        ("x = Some(1)", "a value goes as it is where one that may be None does: write `x` for `Some(x)`"),
        ("x = Vec()", "write `[]`, or `list[int]()` for an empty list of ints"),
        ("lambda", "write an arrow function: `(x) => x * 2`"),
        ("raise(1)", "Fennec has no exceptions: write `fail SomeError(...)`"),
        ("nothing_here", "give it a value first, as `nothing_here = ...`, or check the spelling"),
    ];
    for (body, help) in hints {
        let program = format!("def main(stdout: Stdout):\n    {body}\n");
        assert_eq!(helps(&program), [help], "{body}");
    }
}

#[test]
fn methods_from_other_languages_say_what_fennec_writes() {
    let hints = [
        ("[1].is_empty()", "write `len(x) == 0`"),
        ("[1].contains(1)", "write `item in x`"),
        ("[1].map(1)", "write `[x + 1 for x in items]`"),
        ("[1].sorted()", "write `sorted(x)`"),
        ("[1].first()", "write `items[0]`"),
        ("[1].join(1)", "it's called on what goes between: `\", \".join(names)`"),
        ("[1].push_back(1)", "use `append`"),
        ("(3).to_string()", "write `str(x)`"),
        ("(3).toFixed(2)", "write `f\"{x:.2f}\"`"),
        ("\"a\".to_string()", "it's text already: take it out"),
        ("\"a\".indexOf(1)", "use `find`, which gives `None` when it isn't there"),
        ("\"a\".push(1)", "write `name += \"more\"`, where `name` is `mut`"),
        ("{1: 2}.insert(1)", "a key goes in with its value, as `ages[key] = value`"),
        ("{1: 2}.entries()", "use `items()`"),
        ("{1}.insert(1)", "use `add`"),
        ("{1}.delete(1)", "use `remove`, or `discard` where it may not be there"),
        ("[1] + 3", "put one more item in with `items.append(item)`, or join lists, as `items + [item]`"),
    ];
    for (value, help) in hints {
        let program = format!("def main(stdout: Stdout):\n    stdout.print({value})\n");
        assert_eq!(helps(&program), [help], "{value}");
    }
}

/// `print` is the first thing a newcomer writes, so what it says fits where it's written.
#[test]
fn print_says_what_to_do_where_it_is() {
    const WHY: &str = "a function reaches outside itself only through what's in its signature";
    for (program, help) in [
        (
            "def main():\n    print(1)\n",
            format!("{WHY}, so write `def main(stdout: Stdout):`, then `stdout.print(...)`"),
        ),
        (
            "def report(x: int):\n    print(x)\n\ndef main(stdout: Stdout):\n    report(1)\n",
            format!(
                "{WHY}, so give `report` a `stdout: Stdout` parameter and pass it from `main`, then `stdout.print(...)`"
            ),
        ),
        (
            "test \"it\":\n    print(1)\n",
            format!("{WHY}, so give this test a `(stdout: Stdout)` after its name, then `stdout.print(...)`"),
        ),
        (
            "def report(out: Stdout):\n    print(1)\n\ndef main(stdout: Stdout):\n    report(stdout)\n",
            format!("{WHY}: write `out.print(...)`"),
        ),
    ] {
        assert_eq!(helps(program), [help], "{program}");
    }
    assert_eq!(in_main("print(1)"), ["there's no global `print` @ print"]);
}

/// A capability read by its usual name in a function that wasn't given it says how to give it
/// one, the way a global `print` does, or what it's called when it has one under another name.
#[test]
fn a_capability_that_wasnt_given_says_how_to_give_it() {
    const WHY: &str = "a function reaches outside itself only through what's in its signature";
    for (program, help) in [
        ("def main():\n    stdout.print(1)\n", format!("{WHY}, so write `def main(stdout: Stdout):`")),
        (
            "def main(stdout: Stdout):\n    stdout.print(fs.read(\"x\"))\n",
            format!("{WHY}, so add `fs: Fs` to `main`'s parameters"),
        ),
        (
            "def greet():\n    stdout.print(1)\n\ndef main(stdout: Stdout):\n    greet()\n",
            format!("{WHY}, so give `greet` a `stdout: Stdout` parameter and pass it from `main`"),
        ),
        (
            "def report(out: Stdout):\n    stdout.print(1)\n\ndef main(stdout: Stdout):\n    report(stdout)\n",
            "this function's `Stdout` is called `out`".to_owned(),
        ),
    ] {
        assert_eq!(helps(program), [help], "{program}");
    }
}

/// A name that doesn't exist, spelled nearly like one in sight, is most likely that one, including
/// where `mut` says it's the thing to change.
#[test]
fn a_name_spelled_nearly_like_another_says_so() {
    for (body, help) in [
        ("mut units = [1]\n    grow(ref untis)", "did you mean `units`?"),
        ("mut units = [1]\n    for ref unit in unit:\n        unit += 1", "did you mean `units`?"),
        ("mut units = [1]\n    units.append(unts[0])", "did you mean `units`?"),
        ("stdout.print(growe)", "did you mean `grow`?"),
    ] {
        let program = format!(
            "def grow(ref items: list[int]):\n    items.append(1)\n\ndef main(stdout: Stdout):\n    {body}\n"
        );
        assert_eq!(helps(&program), [help], "{body}");
    }
}

/// A name like nothing in sight guesses at no other name: it says to give it a value.
#[test]
fn a_name_like_nothing_in_sight_guesses_at_none() {
    let none_like = |name: &str| format!("give it a value first, as `{name} = ...`, or check the spelling");
    for (body, name) in [
        ("stdout.print(health)", "health"),
        ("stdout.print(ab)", "ab"),
        ("unit = 1\n    stdout.print(unit, tin)", "tin"),
    ] {
        let program = format!("def main(stdout: Stdout):\n    {body}\n");
        assert_eq!(helps(&program), [none_like(name)], "{body}");
    }
    // What's out of sight isn't suggested, and neither is the standard library.
    let program = "def other():\n    secret = 1\n\ndef main(stdout: Stdout):\n    stdout.print(secrte)\n";
    assert_eq!(helps(program), [none_like("secrte")]);
}

/// `mut` on the wrong argument says which one the function does change.
#[test]
fn mut_on_the_wrong_argument_says_which_one() {
    let program = "def grow(amount: int, ref items: list[int]):\n    items.append(amount)\n\ndef main():\n    mut xs = [1]\n    mut n = 1\n    n += 1\n    grow(ref n, xs)\n";
    let helps = helps(program);
    assert!(
        helps.iter().any(|help| help == "did you mean to put `ref` on `items`, which `grow` does change?"),
        "{helps:?}"
    );
    let nothing_changes =
        "def grow(amount: int):\n    amount + 1\n\ndef main():\n    mut n = 1\n    n += 1\n    grow(ref n)\n";
    assert!(!crate::helps(nothing_changes).iter().any(|help| help.contains("did you mean")));
}

#[test]
fn functions_types_builtins_and_constants_exist_everywhere() {
    let program = "
        from std.math import PI, sqrt

        def double(n: int):
            n * 2

        struct Point:
            x = 0

        def main(stdout: Stdout):
            stdout.print(later(), double(2), Point(), len([1]), PI, sqrt(2.0), zip([1], [2]))
            stdout.print(Point.x if False else 0)

        def later():
            1
    ";
    assert_eq!(problems(program), ["`Point` has nothing called `x` @ Point.x"]);
}

#[test]
fn names_belong_to_the_block_they_are_made_in() {
    let program = "
        if True:
            inside = 1
        stdout.print(inside)
    ";
    assert_eq!(in_main(program), ["`inside` is given a value only inside a block that has ended @ inside"]);
    let program = "
        for n in [1]:
            seen = n
        while False:
            looped = 1
        with channel[int](size=1) as held:
            pass
        stdout.print(n, seen, looped, held)
    ";
    // A loop's own name and a `with`'s aren't given a value with `=`, so nothing says they had one.
    assert_eq!(
        crate::in_main_after("from std.concurrent import channel\n", program),
        [
            "`n` doesn't exist @ n",
            "`seen` is given a value only inside a block that has ended @ seen",
            "`looped` is given a value only inside a block that has ended @ looped",
            "`held` doesn't exist @ held",
        ]
    );
}

/// A name given a value inside a block is gone once the block ends, which reading it says, even
/// one the standard library has a private function called the same.
#[test]
fn a_name_from_a_block_that_ended_says_so() {
    for name in ["item", "taken"] {
        let program = format!(
            "\n        for n in range(3):\n            {name} = n\n        stdout.print({name})\n    "
        );
        assert_eq!(
            in_main(&program),
            [format!("`{name}` is given a value only inside a block that has ended @ {name}")]
        );
    }
    let itself = "
        item = item + 1
        stdout.print(item)
    ";
    assert_eq!(in_main(itself), ["`item` doesn't exist @ item"]);
}

#[test]
fn a_name_is_only_known_after_it_is_made() {
    let program = "
        stdout.print(early)
        early = 1
    ";
    // It's read above the line that gives it its value, which the message says.
    assert_eq!(in_main(program), ["`early` is used before it's given a value @ early"]);
}

#[test]
fn comprehension_and_match_names_stay_inside() {
    let program = "
        squares = [n * n for n in [1, 2] if n > 0]
        kind = match 3:
            case other: other
        stdout.print(squares, kind, n, other)
    ";
    assert_eq!(in_main(program), ["`n` doesn't exist @ n", "`other` doesn't exist @ other"]);
}

#[test]
fn nested_functions_see_the_names_before_them() {
    let program = "
        def outer(start: int):
            def add(n: int):
                n + start + later
            later = 1
            add(1)
    ";
    assert_eq!(
        problems(program),
        ["`later` is written below `add`, which sees only what's above it @ later"]
    );
    let program = "
        def outer(start: int):
            def add(n: int):
                n + start
            [add(n) for n in [1, 2]]
    ";
    assert_eq!(problems(program), Vec::<String>::new());
}

#[test]
fn arrow_function_parameters_exist_inside_them() {
    let program = "
        names = ['a']
        stdout.print(sorted(names, key=name => len(name)), max(names, key=(name) => size))
    ";
    assert_eq!(in_main(program), ["`size` doesn't exist @ size"]);
}

#[test]
fn test_inputs_are_names_in_the_test() {
    let program = "
        test \"reversing\" for items: list[int]:
            assert items.len() >= 0
            assert missing.len() >= 0
    ";
    assert_eq!(problems(program), ["`missing` doesn't exist @ missing"]);
}

#[test]
fn code_after_leaving_early_is_still_checked() {
    let program = "
        def f(n: int):
            return n
            unknown
    ";
    assert_eq!(problems(program), ["`unknown` doesn't exist @ unknown"]);
}

#[test]
fn f_strings_and_collections_are_checked_inside() {
    let program = "
        stdout.print(f\"{a}\", [b], (c, 1), {d}, {e: 1}, {1: g})
    ";
    let missing: Vec<String> = ["a", "b", "c", "d", "e", "g"]
        .iter()
        .map(|name| format!("`{name}` doesn't exist @ {name}"))
        .collect();
    assert_eq!(in_main(program), missing);
}

#[test]
fn extensions_add_methods_to_the_programs_own_types() {
    let program = "
        struct Point:
            x = 0

            def moved(self) -> Point:
                return Point(x=self.x + 1)

            def moved(self) -> Point:
                return self

        extend Point:
            def far(self) -> int:
                return self.moved().x + 'a'

        interface Shape:
            def area(self) -> float

        extend Shape:
            pass

        extend int:
            pass

        extend Nowhere:
            pass

        def main(stdout: Stdout):
            stdout.print(Point().far())
    ";
    assert_eq!(
        problems(program),
        [
            "`Point` already has a method called `moved` @ def moved(self) -> Point",
            "can't use `+` on an int and a str @ self.moved().x + \"a\"",
            "`Shape` is an interface, so it can't be extended @ extend Shape",
            "`int` is built in, so it can't be extended @ extend int",
            "`Nowhere` isn't a type @ extend Nowhere",
        ]
    );
}

/// A program's function, type or constant written twice under one name is refused at the second.
/// Before, the checker kept the second and never looked at the first, a `def` with no body
/// included, and the IR was given both: "main: defined twice" (the `checker` fuzz target,
/// 2026-11-20, -22 and -26).
#[test]
fn a_name_defined_twice_is_refused_at_the_second() {
    let program = "
        def twice(n: int)
        def twice(n: int) -> int:
            return n * 2

        struct Point:
            x: int

        enum Point:
            Here

        LIMIT = 3
        LIMIT = 4

        def main(stdout: Stdout):
            stdout.print(twice(4), Point(x=1).x, LIMIT)
        def main(stdout: Stdout):
            stdout.print(1)
    ";
    assert_eq!(
        problems(program),
        [
            "`twice` has no body @ def twice(n: int)",
            "there's already a function called `twice` @ def twice(n: int) -> int",
            "there's already a type called `Point` @ enum Point",
            "there's already a constant called `LIMIT` @ LIMIT = 4",
            // `twice(4)` calls the first `twice`, the one kept, which gives back nothing.
            "printing this would show nothing: what it calls gives back nothing @ twice(4)",
            "there's already a function called `main` @ def main(stdout: Stdout)",
        ]
    );
}

#[test]
fn a_generic_types_extension_names_its_parameters_and_bounds_make_it_conditional() {
    let program = "
        struct Box[T]:
            item: T

        struct Point:
            x = 0

        extend Box[U]:
            pass

        extend Point[T]:
            pass

        extend Box[T: Eq]:
            def holds(self, item: T) -> bool:
                return self.item == item

        extend Box[T: Enemy]:
            pass

        def main(stdout: Stdout):
            stdout.print(Box(item=1).holds(1) + 1, Box(item=() => 1).holds(() => 2))
            stdout.print([1, 2].count(2) + 'a', [1].index(1) + 1)
    ";
    assert_eq!(
        problems(program),
        [
            "`Box` is generic, so its extension names its type parameters @ extend Box[U]",
            "`Point` isn't generic, so its extension takes no type parameters @ extend Point[T]",
            "`Enemy` isn't an interface @ Enemy",
            "can't use `+` on a bool and an int @ Box(item=1).holds(1) + 1",
            "`holds` needs `T` to fit `Eq`, but here `T` is a () -> int @ Box(item=() => 1).holds(() => 2)",
            "can't use `+` on an int and a str @ [1, 2].count(2) + \"a\"",
            "this might be None @ [1].index(1)",
        ]
    );
}

const ACCOUNT: &str = "struct Account:
    owner: str
    _balance = 0

    def deposit(ref self, amount: int):
        self._balance += amount

    def _audit(self) -> bool:
        return self._balance >= 0

    def same(self, other: Account) -> bool:
        return other._balance == self._balance and self._audit()

    def opened(owner: str, start: int) -> Account:
        return Account(owner=owner, _balance=start)

";

#[test]
fn a_types_own_methods_reach_its_underscore_names() {
    let text = format!(
        "{ACCOUNT}def main(stdout: Stdout):\n    mut account = Account.opened(\"ash\", 5)\n    \
         account.deposit(3)\n    stdout.print(account.same(Account(\"kit\")), Account(owner=\"vex\").owner)\n"
    );
    assert_eq!(problems(&text), Vec::<String>::new());
}

/// What the checker says of a program in several files, each a name and its text, with where
/// each problem is in its own file's text.
fn problems_in_files(files: &[(&str, &str)]) -> Vec<String> {
    let mut sources = fennec_syntax::Sources::new();
    let mut module = fennec_syntax::Module::default();
    for (path, text) in files {
        let base = sources.add(*path, *text);
        match fennec_syntax::parse_at(text, base) {
            Ok(parsed) => module.items.extend(parsed.items),
            Err(problem) => return vec![format!("parse: {}", problem.message)],
        }
    }
    module.files = sources.spans();
    let Err(diagnostics) = fennec_check::check(&module) else { return Vec::new() };
    diagnostics
        .iter()
        .map(|diagnostic| {
            let at = sources.file_at(diagnostic.span).and_then(|(_, text, base)| {
                let start = usize::try_from(diagnostic.span.start.checked_sub(base)?).ok()?;
                let end = usize::try_from(diagnostic.span.end.checked_sub(base)?).ok()?;
                text.get(start..end)
            });
            format!("{} @ {}", diagnostic.message, at.unwrap_or("?"))
        })
        .collect()
}

/// A `_` field or method is its file's: a function, another type, an `extend` and a test written
/// in the file that declares the type read, set and call one, build the type with one, and match
/// it in a `case`, as its own methods do. The program has another file, so each use is found in
/// its file by its span, not taken as the one file a program checked as one text is.
#[test]
fn code_in_a_types_file_reaches_its_underscore_names() {
    let in_its_file = |text: &str| {
        problems_in_files(&[("account.fen", text), ("note.fen", "struct Note:\n    text: str\n")])
    };
    let in_main = |body: &str| {
        in_its_file(&format!(
            "{ACCOUNT}def main(stdout: Stdout):\n    mut account = Account(\"ash\")\n{body}"
        ))
    };
    let empty: [&str; 0] = [];
    assert_eq!(in_main("    stdout.print(account._balance)\n"), empty);
    assert_eq!(in_main("    account._balance = 1\n    stdout.print(account._balance)\n"), empty);
    assert_eq!(in_main("    stdout.print(account._audit())\n"), empty);
    assert_eq!(
        in_main("    made = Account(owner=\"x\", _balance=100)\n    stdout.print(made.owner)\n"),
        empty
    );
    assert_eq!(in_main("    made = copy(account, _balance=9)\n    stdout.print(made.owner)\n"), empty);
    assert_eq!(
        in_main("    match account:\n        case Account(owner, balance): stdout.print(owner, balance)\n"),
        empty
    );
    let more = format!(
        "{ACCOUNT}extend Account:\n    def peek(self) -> int:\n        return self._balance\n\n\
         struct Bank:\n    first: Account\n\n    def held(self) -> int:\n        return self.first._balance\n\n\
         test \"an account starts empty\":\n    assert Account(\"ash\")._balance == 0\n"
    );
    assert_eq!(in_its_file(&more), empty);
}

/// No other file reaches a type's `_` names, of the same kit or another: it reads, sets and
/// calls none, sets none when it builds or copies one, matches none in a `case`, and an
/// `extend` or a test written there reaches none either.
#[test]
fn no_other_file_reaches_a_types_underscore_names() {
    let in_main = |body: &str| {
        let main = format!("def main(stdout: Stdout):\n    mut account = Account(\"ash\")\n{body}");
        problems_in_files(&[("account.fen", ACCOUNT), ("main.fen", &main)])
    };
    let private = "`_balance` is private to `Account`'s file";
    assert_eq!(in_main("    stdout.print(account._balance)\n"), [format!("{private} @ account._balance")]);
    assert_eq!(in_main("    account._balance = 1\n"), [format!("{private} @ account._balance")]);
    assert_eq!(
        in_main("    stdout.print(account._audit())\n"),
        ["`_audit` is private to `Account`'s file @ account._audit()"]
    );
    assert_eq!(
        in_main("    forged = Account(owner=\"x\", _balance=100)\n    stdout.print(forged.owner)\n"),
        [format!("{private} @ 100")]
    );
    // By position, values go to the public fields alone, so there's none left for `100`.
    assert_eq!(
        in_main("    forged = Account(\"x\", 100)\n    stdout.print(forged.owner)\n"),
        ["`Account` takes 1 value @ 100"]
    );
    assert_eq!(
        in_main("    forged = copy(account, _balance=9)\n    stdout.print(forged.owner)\n"),
        [format!("{private} @ 9")]
    );
    assert_eq!(
        in_main("    match account:\n        case Account(owner, balance): stdout.print(owner, balance)\n"),
        [format!("{private} @ case Account(owner, balance):")]
    );
    let peek = "extend Account:\n    def peek(self) -> int:\n        return self._balance\n";
    assert_eq!(
        problems_in_files(&[("account.fen", ACCOUNT), ("peek.fen", peek)]),
        [format!("{private} @ self._balance")]
    );
    let test = "test \"an account starts empty\":\n    assert Account(\"ash\")._balance == 0\n";
    assert_eq!(
        problems_in_files(&[("account.fen", ACCOUNT), ("account_test.fen", test)]),
        [format!("{private} @ Account(\"ash\")._balance")]
    );
}

/// From outside a type's file, its automatic constructor sets its public fields, and its `_`
/// fields take their defaults. One with no default is set by a named constructor, a method
/// without `self` that builds one, or by code in its file.
#[test]
fn a_private_field_with_no_default_needs_a_named_constructor() {
    let account = "struct Account:
    _id: int
    owner: str
    _audit = list[str]()

    def open(owner: str, id: int) -> Account:
        return Account(_id=id, owner=owner)

struct Counter:
    step: int
    _count = 0

";
    let in_main = |body: &str| problems(&format!("{account}def main(stdout: Stdout):\n{body}"));
    assert_eq!(
        in_main("    stdout.print(Account.open(\"ana\", 7).owner, Counter(2).step)\n"),
        Vec::<String>::new()
    );
    let elsewhere = |body: &str| {
        problems_in_files(&[
            ("account.fen", account),
            ("main.fen", &format!("def main(stdout: Stdout):\n{body}")),
        ])
    };
    assert_eq!(
        elsewhere("    stdout.print(Account(owner=\"bo\").owner)\n"),
        [
            "`Account` is built through its named constructors: only code in its file can set `_id` @ Account(owner=\"bo\")"
        ]
    );
    // In its own file, nothing stops it.
    assert_eq!(in_main("    stdout.print(Account(_id=1, owner=\"bo\").owner)\n"), Vec::<String>::new());
    // A type with neither a default nor a named constructor is built in its own file alone.
    let sealed = "struct Sealed:\n    _key: str\n\n    def key(self) -> str:\n        return self._key\n\n\
                  def sealed(key: str) -> Sealed:\n    return Sealed(_key=key)\n";
    assert_eq!(problems(sealed), Vec::<String>::new());
    let opened = "def main(stdout: Stdout):\n    stdout.print(Sealed(_key=\"k\").key())\n";
    assert_eq!(
        problems_in_files(&[("sealed.fen", sealed), ("main.fen", opened)]),
        ["`_key` is private to `Sealed`'s file @ \"k\""]
    );
}

#[test]
fn a_type_another_std_module_imports_still_needs_its_own_import() {
    // `std.net` imports `Duration` for its own use, and that doesn't make it a program's.
    assert_eq!(
        problems("def wait(pause: Duration) -> int:\n    return 1\n"),
        ["`Duration` doesn't exist @ Duration"]
    );
    assert_eq!(
        helps("def wait(pause: Duration) -> int:\n    return 1\n"),
        ["import it from std.time, like `from std.time import Duration`"]
    );
    let imported =
        "from std.time import Duration\n\ndef wait(pause: Duration) -> int:\n    return pause.nanos\n";
    assert_eq!(problems(imported), Vec::<String>::new());
}

/// A source's cleanup and a local's type need the import too: they got past, and the compiler
/// said the mistake was its own.
#[test]
fn a_type_in_a_cleanup_or_on_a_local_needs_its_import() {
    let cleanup = "def lent() -> with int:\n    lend 1 except:\n        held = Deque[int]()\n        \
                   assert len(held) == 0\n";
    assert_eq!(problems(cleanup), ["`Deque` doesn't exist @ Deque"]);
    let local = "def none() -> bool:\n    held: Deque[int]? = None\n    return held is None\n";
    assert_eq!(problems(local), ["`Deque` doesn't exist @ Deque[int]?"]);
    let imported = "from std.collections import Deque\n\n";
    assert_eq!(problems(&format!("{imported}{cleanup}")), Vec::<String>::new());
    assert_eq!(problems(&format!("{imported}{local}")), Vec::<String>::new());
}

/// A value nobody uses is an error, since dropping it is usually a mistake, like `sorted(xs)`
/// for `xs.sort()`. `_ = ...` throws one away on purpose, and a function's last line is what it
/// gives back.
#[test]
fn a_value_nobody_uses_is_an_error() {
    let empty: [&str; 0] = [];
    assert_eq!(
        in_main("xs = [3, 1]\nsorted(xs)\nlen(xs)\nstdout.print(xs)\n"),
        [
            "`sorted` gives back a new list and leaves `xs` as it is @ sorted(xs)",
            "this gives back an int, and nothing uses it @ len(xs)",
        ]
    );
    assert_eq!(
        in_main("mut xs = [3, 1]\n_ = sorted(xs)\nxs.sort()\nxs.append(2)\nstdout.print(xs)\n"),
        empty
    );
    assert_eq!(problems("def last(xs: list[int]) -> int:\n    return len(xs)\n"), empty);
    assert_eq!(
        in_main("mut xs = [1]\nfor x in [1, 2]:\n    xs.pop()\nstdout.print(xs)\n"),
        ["this gives back an int?, and nothing uses it @ xs.pop()"]
    );
}

#[test]
fn each_underscore_throws_away_what_its_given_whatever_its_type() {
    let empty: [&str; 0] = [];
    let body = "mut numbers = [1]\nmut words = [\"a\"]\n_ = numbers.pop()\n_ = words.pop()\n_, one = (1, \"x\")\n_, two = (\"y\", 2)\nstdout.print(numbers, words, one, two)\n";
    assert_eq!(in_main(body), empty);
    let read = in_main("_ = 1\nstdout.print(_)\n");
    assert_eq!(read, ["`_` throws away what it's given, so it can't be read @ _"]);
}

/// A top-level name is private to its kit already, so `_` at its start is a mistake, for a
/// function, a type, an interface, an alias or a constant. A field's or method's `_` is fine.
#[test]
fn a_top_level_name_doesnt_start_with_an_underscore() {
    let source = "_LIMIT = 3\n\nstruct _Box:\n    _size = 1\n\n    def _grown(self) -> int:\n        return self._size + _LIMIT\n\ninterface _Sized:\n    def size(self) -> int\n\ntype _Count = int\n\ndef _helper() -> _Box:\n    return _Box()\n\ndef main(stdout: Stdout):\n    stdout.print(_helper()._size)\n";
    let found = problems(source);
    let named: Vec<&str> = found.iter().filter_map(|problem| problem.split('`').nth(1)).collect();
    // `main` reads `_size` in the file that declares `_Box`, which a `_` field allows.
    assert_eq!(named, ["_LIMIT", "_Box", "_Sized", "_Count", "_helper"], "{found:?}");
    assert!(found[0].starts_with("`_LIMIT` is a top-level name, so it doesn't start with `_`"), "{found:?}");
    assert_eq!(
        helps("_LIMIT = 3\n\ndef main(stdout: Stdout):\n    stdout.print(_LIMIT)\n"),
        ["top-level names are already private to the kit; `_` marks a private field or method"]
    );
}

/// The standard library is one kit: its modules use each other's helpers, which a program can't
/// import, or reach through the module, since they aren't exported. Nothing in it starts with `_`
/// at the top level either, which every check would report.
#[test]
fn a_program_reaches_only_what_the_standard_library_exports() {
    let hidden = "`std.json` has nothing called `article`";
    let imported = problems(
        "from std.json import article\n\ndef main(stdout: Stdout):\n    stdout.print(article(\"x\"))\n",
    );
    assert!(imported.first().is_some_and(|problem| problem.starts_with(hidden)), "{imported:?}");
    let reached = problems(
        "from std import json\n\ndef main(stdout: Stdout):\n    stdout.print(json.article(\"x\"))\n",
    );
    assert!(reached.first().is_some_and(|problem| problem.starts_with(hidden)), "{reached:?}");
    let empty: [&str; 0] = [];
    assert_eq!(
        problems("from std.json import dumps\n\ndef main(stdout: Stdout):\n    stdout.print(dumps([1]))\n"),
        empty
    );
}

/// A type defines an operator once for each type on its right, and a use of it calls the one for
/// exactly that type. A second for the same type is refused, and a named method still has one
/// meaning.
#[test]
fn an_operator_is_defined_once_for_each_type_on_its_right() {
    let program = "
        struct Meters:
            value: float

            def /(self, other: float) -> Meters:
                return Meters(value=self.value / other)

            def /(self, other: Meters) -> float:
                return self.value / other.value

            def /(self, other: Meters) -> int:
                return 1

            def half(self) -> Meters:
                return self / 2.0

        def main(stdout: Stdout):
            ratio: float = Meters(value=6.0) / Meters(value=3.0)
            scaled: Meters = Meters(value=6.0) / 2.0
            stdout.print(ratio, scaled.value, Meters(value=1.0).half().value)
    ";
    assert_eq!(
        problems(program),
        ["`Meters` already has a `/` taking Meters on its right @ def /(self, other: Meters) -> int"]
    );
}

/// Two parameters, fields, cases or names of one line can't share a name: only one of them could
/// ever be read, and each was taken without a word.
#[test]
fn two_things_in_one_place_cant_share_a_name() {
    let declared = "
        struct Point:
            x: int
            x: str

        enum Color:
            Red
            Mix(a: int, a: str)
            Red

        error Missing:
            path: str
            path: str

        struct Pair[T, T]:
            first: T

        interface Shape:
            def area(self) -> int
            def area(self) -> int

        struct Square:
            side: int

            def grow(self, by: int, by: int) -> int: return by

        def moved(x: int, x: int) -> int: return x

        def first[T, T](item: T) -> T: return item

        def main(stdout: Stdout):
            def inner(a: int, a: int) -> int: return a
            stdout.print(1)
    ";
    assert_eq!(
        problems(declared),
        [
            "`Point` has two fields called `x` @ x: str",
            "`Mix` has two fields called `a` @ a: str",
            "`Color` has two cases called `Red` @ Red",
            "`Missing` has two fields called `path` @ path: str",
            "`Pair` has two type parameters called `T` @ T",
            "`Shape` has two methods called `area` @ def area(self) -> int",
            "`grow` has two parameters called `by` @ by: int",
            "`moved` has two parameters called `x` @ x: int",
            "`first` has two type parameters called `T` @ T",
            "`inner` has two parameters called `a` @ a: int",
        ]
    );
}

/// The same for the names one line binds, and an argument given twice by name.
#[test]
fn one_line_cant_give_a_name_twice() {
    let inside = "
        struct Point:
            x: int
            y: int

        def main(stdout: Stdout):
            pairs = [(1, 2)]
            for a, a in pairs: stdout.print(a)
            b, b = (1, 2)
            total = [c for c, c in pairs]
            match pairs[0]:
                case (d, d): stdout.print(d)
            match Point(x=1, y=2):
                case Point(e, e): stdout.print(e)
            moved = copy(Point(x=1, y=2), x=3, x=4)
            stdout.print(b, total, moved, pairs.fold(0, (f, f) => 1))
            stdout.print(sorted([1], reverse=True, reverse=False))
    ";
    assert_eq!(
        problems(inside),
        [
            "this `for` has two names called `a` @ for a, a in pairs",
            "this line sets two names called `b` @ b, b",
            "this `for` has two names called `c` @ [c for c, c in pairs]",
            "this case has two names called `d` @ case (d, d):",
            "this case has two names called `e` @ case Point(e, e):",
            "`x` is given twice @ 4",
            "this function has two parameters called `f` @ (f, f) => 1",
            "`reverse` is given twice @ False",
        ]
    );
    let locked = "
        struct Box:
            count: int

        def main(stdout: Stdout):
            shared box = Box(count=1)
            lock ref box, ref box:
                box.count += 1
    ";
    assert_eq!(problems(locked), ["this `lock` has two names called `box` @ ref box"]);
    assert_eq!(
        helps(locked),
        ["a `lock` takes each value once: take one of them out, or give it its own name"]
    );
    let taken = "
        enum Seen:
            Left(a: int, b: int)
            Right(a: int, b: int)

        def main(stdout: Stdout):
            for _, _ in [(1, 2)]: stdout.print(1)
            _, _ = (1, 2)
            match (1, 2):
                case (_, _): stdout.print(2)
            seen = Seen.Left(1, 2)
            match seen:
                case .Left(a, _) | .Right(_, a): stdout.print(a)
    ";
    assert_eq!(problems(taken), Vec::<String>::new());
}

/// What nests a line or a block inside another of its kind took twice as long to check for each
/// level, or four times, so a `match` 28 deep took over a minute, and a `min` 20 deep.
#[test]
fn deep_nesting_checks_in_no_time() {
    let depth = 40;
    let lines = |text: &str, level: usize| format!("{}{text}\n", "    ".repeat(level));
    let opened: String =
        (0..depth).map(|level| lines("match x:", level * 2 + 1) + &lines("case 1:", level * 2 + 2)).collect();
    let closed: String = (0..depth).rev().map(|level| lines("case _: pass", level * 2 + 2)).collect();
    let innermost = lines("stdout.print(x)", depth * 2 + 1);
    let matches = format!("def main(stdout: Stdout):\n    x = 1\n{opened}{innermost}{closed}");
    let nested = |before: &str, inside: &str, after: &str| {
        let value = format!("{}{inside}{}", before.repeat(depth), after.repeat(depth));
        format!("def main(stdout: Stdout):\n    items = [3, 1]\n    stdout.print({value})\n")
    };
    let sources = [
        matches,
        nested("min(", "4", ", 9)"),
        nested("len(str(", "4", "))"),
        nested("sorted(", "items", ")"),
        nested("sorted(", "items", ", key=(n) => -n)"),
        nested("sum([", "1", " for _ in items])"),
    ];
    for source in sources {
        let started = std::time::Instant::now();
        assert_eq!(problems(&source), Vec::<String>::new());
        assert!(started.elapsed().as_secs() < 20, "{:?} for:\n{source}", started.elapsed());
    }
}

/// Types that hold each other took the square of how many there are to check, or worse: 600 in a ring
/// saved as JSON took 12 s with optimizations, and minutes without.
#[test]
fn many_types_that_hold_each_other_check_in_no_time() {
    let many = 300;
    let types: Vec<String> = (0..many)
        .map(|at| {
            let (next, far) = ((at + 1) % many, (at * 5 + 2) % many);
            format!("struct S{at}:\n    next: list[S{next}]\n    far: dict[str, S{far}]\n\n")
        })
        .collect();
    let types = types.concat();
    let program = format!(
        "from std import json\n\n{types}def main(stdout: Stdout):\n    \
         stdout.print(json.dumps(S0(next=[], far={{}})))\n"
    );
    let started = std::time::Instant::now();
    // Each type is checked inside the one that holds it, so it takes the stack every command gives a
    // check, not a test's.
    let check = std::thread::Builder::new().stack_size(1 << 28).spawn(move || problems(&program));
    assert_eq!(check.unwrap().join().unwrap(), Vec::<String>::new());
    assert!(started.elapsed().as_secs() < 20, "{:?}", started.elapsed());
}

/// A function inside another sees what's above it, so one written below it "doesn't exist" there.
#[test]
fn a_function_inside_another_is_called_only_below_it() {
    let program = "
        x = twice(1)
        def twice(n: int) -> int: return n * 2
        stdout.print(x)
    ";
    assert_eq!(in_main(program), ["`twice` is called above the line that writes it @ twice"]);
    let each_other = "
        def even(n: int) -> bool: return n == 0 or odd(n - 1)
        def odd(n: int) -> bool: return n != 0 and even(n - 1)
        stdout.print(even(4), odd(4))
    ";
    assert_eq!(in_main(each_other), ["`odd` is written below `even`, which sees only what's above it @ odd"]);
}

/// A field written as other languages do says what to write, not to make a field of the first word.
#[test]
fn a_field_with_two_words_says_what_to_write() {
    for (line, help) in [
        ("mut count: int", "take out `mut`: a field is its name and its type, as `count: int`"),
        ("let count = 3", "take out `let`: a field is its name and its type, as `count: int`"),
        ("int count", "write its name first, as `count: int`"),
        ("Point place", "write its name first, as `place: Point`"),
        ("count int", "write `count: int`"),
    ] {
        let first = line.split(' ').next().unwrap_or_default();
        let found = fennec_syntax::parse(&format!("struct Held:\n    {line}\n")).unwrap_err();
        assert_eq!(found.message, format!("field `{first}` needs a type or a default"));
        assert_eq!(found.help.as_deref(), Some(help), "{line}");
    }
}

/// `if ready: n = 1 else: n = 2` read as `1 else: n = 2`, whose `else` never ran, and said nothing.
#[test]
fn an_else_after_what_is_never_none_is_refused() {
    let never = "this is never None, so its `else` never runs";
    let nothing = "this gives nothing back, so it has no `else`";
    for (line, said, at) in [
        ("if n > 7: n = 1 else: n = 2", never, "1"),
        ("if n > 7: n += 1 else: n -= 1", never, "1"),
        ("n = 3 else 4", never, "3"),
        ("n = len([n]) else: return", never, "len([n])"),
        ("if n > 7: stdout.print(1) else: stdout.print(2)", nothing, "stdout.print(1)"),
        ("if n > 7: n = [n][0] else: n = 2", never, "[n][0]"),
        ("if n > 7: n = max([n]) else: n = 2", never, "max([n])"),
        ("stdout.print(1) else 3", nothing, "stdout.print(1)"),
    ] {
        let found = in_main(&format!("\n    mut n = 1\n    {line}\n    stdout.print(n)"));
        assert_eq!(found, [format!("{said} @ {at}")], "{line}");
    }
    // One known not to be None here is only not needed.
    for fine in [
        // Those that stop the program instead are `unused-else`'s to say.
        "first = [1][0] else return\n    stdout.print(first, max([first]) else 3)",
        "found: int? = 3\n    stdout.print(found else 4)",
        "found = [1].get(0)\n    if found is None: return\n    stdout.print(found else 4)",
        "for each in [1, None]:\n        if each is not None and (each else 0) > 0: stdout.print(each)",
    ] {
        assert_eq!(in_main(&format!("\n    {fine}")), Vec::<String>::new(), "{fine}");
    }
}

/// A function's type says what it takes, not under which names.
#[test]
fn a_function_held_as_a_value_takes_nothing_by_name() {
    let program = "
        def go(work: (int, int) -> int) -> int:
            return work(b=1, a=2)
    ";
    assert_eq!(problems(program), ["a function held as a value has no names for its arguments, as `b=` @ 1"]);
}

/// The fix for `int? | str` said `(int? | str)?`, which is refused too.
#[test]
fn an_optional_in_a_union_is_told_to_go_around_it() {
    let help = |program: &str| helps(program).first().cloned().unwrap_or_default();
    let said = "write `(int | str)?`: an optional says it can be missing";
    assert_eq!(help("def f(n: int? | str): pass\n"), said);
    assert_eq!(help("def f(n: int | str | None): pass\n"), said);
}

/// Python's name for something a std module has under another name, or that comes through a
/// capability, says what to write here.
#[test]
fn pythons_name_in_a_std_module_says_what_to_write() {
    for (line, wanted) in [
        ("from std import path\n\ndef f():\n    _ = path.join(\"a\", \"b\")\n", "`Path(folder) / name`"),
        ("from std import time\n\ndef f():\n    time.sleep(1.0)\n", "`clock.sleep(500ms)`"),
        ("from std.random import randint\n\ndef f():\n    _ = randint(1, 6)\n", "`mut rng = Random(7)`"),
        ("from std import fs\n\ndef f():\n    _ = fs.open(\"a\")\n", "`fs: Fs` in `main`'s parameters"),
    ] {
        let said = helps(line);
        assert!(said.iter().any(|help| help.contains(wanted)), "{line}: {said:?}");
    }
}

/// A capability's methods are built in, and what's said of one it hasn't got counts all of them:
/// `exist` is a slip for `exists`, and the list has `list_dir`.
#[test]
fn a_capabilitys_built_in_methods_are_all_named() {
    let help = |call: &str| helps(&format!("def f(fs: Fs) fails IoError:\n    _ = fs.{call}(\"a\")?\n"));
    assert_eq!(help("exist"), ["did you mean `exists`?"]);
    assert!(help("contents").iter().any(|said| said.contains("`list_dir`") && said.contains("`walk`")));
}

/// Going over a dict a call gives back names the call, not `...`.
#[test]
fn both_of_a_dict_a_call_gives_are_gone_over_by_its_items() {
    let source = "def ages() -> dict[str, int]: return {\"ann\": 3}\n\n\
        def f():\n    for name, age in ages(): pass\n";
    assert_eq!(helps(source), ["go over both with `for name, age in ages().items()`"]);
}

/// An operator a declared type hasn't got says how to get it, not to make both sides numbers.
#[test]
fn an_operator_a_type_hasnt_got_says_how_to_have_it() {
    let help = |line: &str| {
        helps(&format!(
            "from std.math import Vec2\nfrom std.time import Time\n\nstruct Money:\n    pence: int\n    \
             def +(self, other: Money) -> Money: return Money(self.pence + other.pence)\n\n\
             struct Steps:\n    count: int\n    \
             def *(self, by: int) -> Steps: return Steps(self.count * by)\n\n\
             def f(v: Vec2, m: Money, at: Time):\n    _ = {line}\n"
        ))
    };
    assert_eq!(help("v / 2.0"), ["multiply it instead, as `value * (1.0 / by)`"]);
    // A `Duration` and `Steps` multiply by whole numbers only, so that advice would be refused.
    assert_eq!(help("4s / 2"), ["divide its seconds, as `Duration.seconds(value.as_seconds() / by)`"]);
    assert!(help("Steps(4) / 2")[0].contains("give `Steps` one of its own"), "{:?}", help("Steps(4) / 2"));
    assert_eq!(
        help("2.0 * v"),
        ["the one on the left says what `*` does: put a Vec2 first, as `value * by`"]
    );
    assert_eq!(help("m - m"), ["give `Money` one of its own, as `def -(self, other: Money) -> Money:`"]);
    assert_eq!(help("m * 3"), ["give `Money` one of its own, as `def *(self, other: int) -> Money:`"]);
    assert_eq!(help("at * 3"), ["`Time` has `+` and `-`"]);
}

/// Another language's method on a std type, or on a list, says the one Fennec has.
#[test]
fn another_languages_method_says_fennecs() {
    let help = |line: &str| {
        helps(&format!(
            "from std.collections import Counter, Heap\nfrom std.path import Path\nfrom std.re import Regex\n\n\
             def f(found: Regex, counts: Counter[str], heap: Heap[int], file: Path, names: list[str], text: str):\n    _ = {line}\n"
        ))
    };
    for (line, wanted) in [
        ("found.findall(text)", "use `find_all(text)`"),
        ("counts.count(text)", "write `counts[item]`, which is 0 for one it hasn't seen"),
        ("heap.top()", "use `peek()`"),
        ("file.suffix()", "use `extension()`, which leaves the `.` out"),
        ("names.set(0, text)", "write `items[0] = value`"),
        ("names.zip(names)", "write `zip(left, right)`"),
        ("text.repeat(3)", "write `name * 3`"),
    ] {
        assert_eq!(help(line), [wanted], "{line}");
    }
}

/// A function, a module or a type other languages have says what Fennec writes for it.
#[test]
fn another_languages_function_or_type_says_fennecs() {
    let value = |line: &str| {
        helps(&format!("def shown(count: int) -> str:\n    _ = {line}\n    return f\"{{count}}\"\n"))
    };
    for (line, wanted) in [
        ("json.dumps(count)", "import it at the top of the file: `from std import json`"),
        ("math.sqrt(2.0)", "import it at the top of the file: `from std import math`"),
        ("deepcopy(count)", "a plain `=` makes a copy already: `kept = value`"),
        ("parseInt(\"1\")", "write `int.parse(text)?`, or `float.parse(text)?`"),
        ("bool(count)", "write the test itself, as `count != 0` or `len(items) > 0`"),
        (
            "self.count",
            "only a method has a `self`: write `def shown` under a type's fields, with `self` first",
        ),
        ("count != None", "take the test out: an int always holds a value, as its type has no `?`"),
    ] {
        assert_eq!(value(line), [wanted], "{line}");
    }
    let ty = |ty: &str| helps(&format!("def shown(given: {ty}):\n    _ = given\n"));
    for (name, wanted) in [
        ("int64", "write `int`"),
        ("HashMap[str, int]", "write `dict[str, int]`, with its keys' type and then its values'"),
        ("Tuple[int, int]", "write what it holds in brackets, as `(int, str)`"),
        ("Iterator", "write it like `Iterator[int]`"),
        ("array", "write it like `array[int, 4]`"),
    ] {
        assert_eq!(ty(name), [wanted], "{name}");
    }
}

/// Two functions by one name in blocks of their own are each checked by its own parameters and
/// what it does: the last one written stood for both.
#[test]
fn two_functions_by_one_name_in_blocks_of_their_own_are_two() {
    let program = |lock: &str| {
        format!(
            "
        def main(stdout: Stdout):
            shared count = 1
            shared other = 2
            if len('a') == 1:
                def bump(at: int) -> int:
                    lock ref other:
                        other += at
                    return at
                stdout.print(bump(1))
                {lock}
            else:
                def bump(at: str) -> int:
                    return len(at)
                lock ref count:
                    count += bump('ab')
    "
        )
    };
    assert_eq!(problems(&program("pass")), Vec::<String>::new());
    let inside = "lock ref count: count += bump(1)";
    assert_eq!(problems(&program(inside)), ["`bump` takes `other`'s lock while `count` is locked @ bump(1)"]);
    let wrong = "stdout.print(bump('a'))";
    assert_eq!(problems(&program(wrong)), ["`at` should be an int, but this is a str @ \"a\""]);
    // What's written in one is found by the one it's in.
    let deeper = "
        def main(stdout: Stdout):
            if len('a') == 1:
                def outer(at: int) -> int:
                    def inner(by: int) -> int: return at + by
                    return inner(1)
                stdout.print(outer(1))
            if len('b') == 1:
                def outer(at: str) -> str:
                    def inner(by: str) -> str: return at + by
                    return inner('a')
                stdout.print(outer('b'))
    ";
    assert_eq!(problems(deeper), Vec::<String>::new());
}

/// A function's type that gives nothing back is written `() -> nothing`, which other languages
/// write another way: each says so.
#[test]
fn a_functions_type_that_gives_nothing_says_how_its_written() {
    let program = |ty: &str| {
        format!(
            "def shown(work: {ty}):\n    work()\n\ndef main(stdout: Stdout):\n    shown(() => stdout.print(1))\n"
        )
    };
    let how = "the type of a function that gives nothing back is written `() -> nothing`, with what it takes in the brackets";
    let value = "`work` gives back `None`, which is a value: the type of a function that gives nothing back is `() -> nothing`";
    assert_eq!(helps(&program("() -> None")), [value, how]);
    assert_eq!(helps(&program("()")), [how, how]);
    // One a field holds too, called on the last line: `-> None` on the `def` would only be refused.
    let field = "
        struct Game:
            tell: (int) -> None

            def say(self, count: int):
                self.tell(count)
    ";
    assert_eq!(helps(field), [value.replace("work", "self.tell")]);
    assert_eq!(helps(&program("() -> void")).len(), 1);
    let none: [&str; 0] = [];
    assert_eq!(helps(&program("() -> nothing")), none);
}

/// What someone who knows Python, Java or C# writes first in a method, in `main` and to read
/// JSON. A field named without its `self` was told to be given a value, and `fennec fix` made the
/// last line of `main` the program's exit code.
#[test]
fn a_mistake_from_another_language_says_what_to_write() {
    let cat = "struct Cat:\n    name: str\n\n    def loud(self) -> str:\n        return self.name.upper()\n";
    let main = "def main(stdout: Stdout):\n    stdout.print(Cat(\"a\").loud())\n";
    let field = "a field of `self`'s is written with it: `self.name`";
    let method = "a method of `self`'s is written with it: `self.loud`";
    for (body, help) in [
        ("def low(self) -> str:\n        return name.lower()", vec![field]),
        ("def low(self) -> str:\n        return f\"{name}!\"", vec![field]),
        ("def twice(self) -> str:\n        return loud() + loud()", vec![method, method]),
    ] {
        assert_eq!(helps(&format!("{cat}\n    {body}\n\n{main}")), help, "{body}");
    }
    // With no `self` in hand it's taken first, or the function takes the name itself.
    let made = format!("{cat}\n    def made() -> Cat:\n        return Cat(name)\n\n{main}");
    let none = "a field is one value's own, and `made` has none: write `self` first in its parameters, then `self.name`, or give it a `name` of its own";
    assert_eq!(helps(&made), [none]);

    // A case written without its dot.
    let seat = "enum Seat:\n    Free\n    Held(by: str)\n\ndef main(stdout: Stdout):\n    seat = Seat.Held(\"ann\")\n    stdout.print(";
    let dotted = "a case of `Seat` is written with a dot: `.Free`";
    assert_eq!(helps(&format!("{seat}seat == Free)\n")), [dotted]);
    assert_eq!(helps(&format!("{seat}seat in [Free, .Free])\n")), [dotted]);

    let last = "the last line of `main` gives back a value that nothing uses @ len([1])";
    assert_eq!(problems_as_written("def main():\n    len([1])\n"), [last]);
    assert_eq!(problems_as_written("def main():\n    _ = len([1])\n"), Vec::<String>::new());

    let job = "from std import json\nfrom std.json import loads\n\nstruct Job:\n    id: int\n\n";
    for (read, help) in [
        ("json.loads(Job, text)", "write `json.loads[Job](text)`"),
        ("json.loads(list[Job], \"[]\")", "write `json.loads[list[Job]](\"[]\")`"),
        ("loads(Job, text)", "write `json.loads[Job](text)`"),
    ] {
        let program = format!("{job}def read(text: str) -> Job fails ParseError:\n    return {read}?\n");
        assert_eq!(helps(&program), [help], "{read}");
    }
    let written = format!(
        "{job}def saved(job: Job) fails IoError:\n    mut path = \"a.json\"\n    json.dump(job, ref path)?\n"
    );
    assert_eq!(
        helps(&written),
        ["pass a type that has it, as one of your own with `def write(ref self, data: bytes) fails IoError`"]
    );

    let query = "from std.sqlite import open\nfrom std.sql import SqlError\n\ndef made(fs: Fs) fails IoError | SqlError:\n    with open(fs, \"a.db\")? as db:\n        db.execute(\"drop table notes\")?\n";
    assert_eq!(
        helps(query),
        [
            "write `t` before its quotes, in place of an `f`, as `t\"select * from notes\"`: a value in its `{}`s stays apart from the text"
        ]
    );
    let find = "def find(n: int) -> int fails InvalidValue:\n    if n > 1:\n        return InvalidValue(\"many\")\n    return n\n";
    assert_eq!(
        helps(find),
        ["write `fail` where `return` is: a failure goes out by `fail`, as `fail Missing()`"]
    );
    for (body, help) in [
        ("stdout.print(\",\".join([1, 2]))", "make each text, as `[str(each) for each in items]`"),
        (
            "assert raises(int.parse(\"a\"))",
            "a test asks what a call fails with: write `assert f() fails Missing()`",
        ),
        (
            "ends, take = channel[int](4)",
            "import it from std.concurrent, like `from std.concurrent import channel`",
        ),
        ("ages = {ada: 36}", "a key that's text goes in quotes, as `{\"ada\": ...}`"),
        ("sleep(1s)", "write `clock.sleep(1s)`, and take `clock: Clock` as a parameter of `main`"),
        (
            "with launch as tasks:\n        stdout.print(1)",
            "write `with launch(() => work())?:`: the task has ended when the block does",
        ),
        (
            "heapq.heappop(1)",
            "`Heap` is in `std.collections`: `heap = Heap.of([3, 1, 2])`, then `heap.push(5)` and `heap.pop()`",
        ),
        (
            "ends = channel[int](4)",
            "import it from std.concurrent, like `from std.concurrent import channel`",
        ),
    ] {
        assert_eq!(helps(&format!("def main(stdout: Stdout):\n    {body}\n")), [help], "{body}");
    }
}

/// What a mistake with time, bytes, a set, a tuple, a bool or one of std's types is told to write.
/// `env["HOME"]` and `for line in stdin:` were told to define a method on a type of std's, and
/// `wait.seconds` to call `seconds()`, which makes a `Duration`.
#[test]
fn a_mistake_with_a_type_of_stds_says_what_reads_it() {
    let unit = "write its unit after the number, as `2s` or `500ms`, or for one worked out `1s * count`";
    let bool_added = "a bool isn't a number: write `int(ready)`, which is 1 or 0";
    let args = "`args[0]` is the first the program was given, `len(args)` is how many, and `list(args)` holds them all";
    let seeds = "make a generator from it, as `mut rng = Random(entropy.seed())`, after `from std.random import Random`";
    for (body, help) in [
        ("clock.sleep(1)", unit),
        ("stdout.print(1s + 5)", unit),
        ("stdout.print((clock.now() - clock.now()).seconds)", "use `as_seconds()`"),
        ("stdout.print((5s).seconds())", "use `as_seconds()`"),
        (
            "stdout.print(env[\"HOME\"])",
            "read a variable with `env.get(\"HOME\")`, which gives `None` where it isn't set",
        ),
        ("for line in stdin: stdout.print(line)", "loop over `stdin.lines()`"),
        ("stdout.print(args.get(0))", args),
        ("stdout.print(args.first)", args),
        ("stdout.print(args[1:])", "make a list of it first, as `list(args)[1:]`"),
        ("stdout.print(\"-q\" in args)", "make a list of it first, as `\"--quiet\" in list(args)`"),
        (
            "one, two = args\n    stdout.print(one, two)",
            "a program can be given any number, so look at `len(args)` first, then write `first = args[0]`",
        ),
        ("stdout.print(entropy.randint(1, 6))", seeds),
        ("stdout.print(job[\"id\"])", "read a field as `job.id`"),
        ("stdout.print(job[0])", "define `def [](self, index: ...)` to index it"),
        (
            "a, b = (1, 2, 3)\n    stdout.print(a, b)",
            "give each a name, and `_` to one that isn't used, as `x, y, _ = place`",
        ),
        ("a, b, c = (1, 2)\n    stdout.print(a, b, c)", "take out the names it has no value for"),
        ("mut held = {1}\n    held.append(2)\n    stdout.print(held)", "use `add`"),
        ("stdout.print(True + 1, 2)", bool_added),
        (
            "stdout.print(sum([True]))",
            "count the ones that are true, as `sum(1 for each in answers if each)`",
        ),
        (
            "stdout.print(made())",
            "write the type in brackets after the name, as `loaded[int](...)`, or pass values that show it",
        ),
        ("stdout.print(take(\"a\"))", "make bytes of the text, as `text.encode()`"),
        ("stdout.print(told(\"a\".encode()))", "read the bytes as text, as `data.decode()?`"),
        (
            "stdout.print(json.dumps(Held(() => 1)))",
            "write `@skip` above the field and give it a default, to leave it out",
        ),
    ] {
        let program = format!(
            "from std import json\n\nstruct Job:\n    id: int\n\nstruct Held:\n    work: () -> int\n\n\
             def made[T]() -> list[T]:\n    return list[T]()\n\ndef take(data: bytes) -> int:\n    return len(data)\n\n\
             def told(text: str) -> int:\n    return len(text)\n\n\
             def main(args: Args, stdout: Stdout, clock: Clock, env: Env, stdin: Stdin, entropy: Entropy):\n    \
             job = Job(1)\n    {body}\n    _ = job\n"
        );
        assert!(helps(&program).iter().any(|said| said == help), "{body}: {:?}", helps(&program));
    }
}

/// A secret that isn't text or bytes can't be compared, whatever with. Beside a number it was told
/// to make a secret of the number too, which is refused just the same.
#[test]
fn comparing_a_secret_of_a_number_is_told_once() {
    for right in ["3", "Secret.of(3)"] {
        let program = format!(
            "from std.crypto import Secret\n\ndef same(pin: Secret[int]) -> bool:\n    return pin == {right}\n"
        );
        let help = "hold it as text or bytes, or compare what `expose_secret()` gives";
        assert_eq!(helps(&program), [help], "{right}");
    }
}

/// A type with cases where a value goes, a field of one, and a type or an error in the wrong form,
/// each told what to write. `len(Shape)` and `for each in Shape:` were told to call `Shape(...)`,
/// `shape.r` was shown a `case .Circle(radius):` the enum doesn't have, and `(int)`, a tuple of one
/// thing, was called "a (int,)" and left there.
#[test]
fn a_mistake_with_a_type_that_has_cases_names_its_cases() {
    let one_of = "a value is one of its cases, as `Shape.Dot`: to go through several, write them in a list";
    let lost =
        "a value is one of its cases, as `Lost.Gone(...)`: to go through several, write them in a list";
    let types = "enum Shape:\n    Dot\n    Round(size: float, edge: int)\n\nenum Side:\n    Left\n    Right\n\n\
                 error Lost:\n    Gone(name: str)\n    Shut\n\nerror Late:\n    by: int\n\n";
    for (rest, help) in [
        ("def go() -> int:\n    return len(Shape)\n", one_of),
        ("def go():\n    for each in Shape: pass\n", one_of),
        ("def go() fails Lost:\n    fail Lost\n", lost),
        (
            "def go(shape: Shape) -> int:\n    return shape.edge\n",
            "get them with `match`, like `case .Round(size, edge):`",
        ),
        (
            "def go(shape: Shape) -> str:\n    return shape.name\n",
            "write `str(value)` for the case as text, as `Color.Red`: for other words, write a method with a `match`",
        ),
        (
            "def go(side: Side) -> int:\n    return side.value\n",
            "its cases hold nothing: `match` it, or write a method that gives what each stands for",
        ),
        (
            "def go() fails Lost:\n    fail \"gone\"\n",
            "give it a case of what the function `fails` with, as `fail .Gone(...)`",
        ),
        (
            "def go() fails Late:\n    fail \"late\"\n",
            "give it what the function `fails` with, as `fail Late(...)`",
        ),
        ("def go():\n    fail \"late\"\n", "declare error types with `error`, like `error NotFound:`"),
        (
            "def go() fails (Lost):\n    fail .Shut\n",
            "take out the brackets, and write `|` between several, as `fails LoadError | SaveError`",
        ),
        (
            "def go(size: (int)):\n    _ = size\n\ndef on():\n    go(3)\n",
            "`(int)` is a tuple of one thing: take out the brackets, as `int`",
        ),
        (
            "def go(size: (int?)):\n    _ = size\n\ndef on():\n    go(3)\n",
            "`(int?)` is a tuple of one thing: take out the brackets, as `int?`",
        ),
        (
            "def go(sizes: list[(int)]):\n    _ = sizes\n\ndef on():\n    go([3])\n",
            "`(int)` is a tuple of one thing: take out the brackets, as `int`",
        ),
        (
            "def go(rows: list[list[int]]) -> int:\n    return rows[0, 1]\n",
            "index one at a time, as `rows[0][1]`",
        ),
        ("Names = list[str]\n", "write `type Names = list[str]`"),
        ("Grid = dict[str, list[(int, Side)]]\n", "write `type Grid = dict[str, list[(int, Side)]]`"),
        ("Pair = tuple[int, str]\n", "write `type Pair = (int, str)`"),
        ("Number = int | float\n", "write `type Number = int | float`"),
        ("Hero = Side\n", "write `type Hero = Side`"),
        (
            "def go():\n    held = dict[str, int]\n    _ = held\n",
            "call it to make one, as `dict[str, int]()`, or name the type, as `type Held = dict[str, int]`",
        ),
        (
            "Names = 3\n\ndef go(names: Names):\n    _ = names\n",
            "it's a constant: a type gets a name as `type Names = list[int]` does",
        ),
    ] {
        assert_eq!(helps(&format!("{types}{rest}")), [help], "{rest}");
    }
}

/// `shape == Shape.Round`, with no value for its field, was told that and, of the same words, that
/// `.Round` is how to write it.
#[test]
fn a_case_missing_its_field_is_told_that_alone() {
    let program = "enum Shape:\n    Dot\n    Round(size: float)\n\ndef go(shape: Shape) -> bool:\n    return shape == Shape.Round\n";
    assert_eq!(problems(program), ["`Shape.Round` needs a value for `size` @ Shape.Round"]);
}

/// `find(name) else 0 == 5` has `0 == 5` for its default, which nobody means. It was told to convert
/// one of the two sides.
#[test]
fn a_comparison_after_an_else_is_told_to_go_round_it() {
    let program = |line: &str| {
        format!(
            "def find(name: str) -> int?:\n    return len(name)\n\ndef go(name: str, ready: bool?) -> bool:\n    return {line}\n"
        )
    };
    let said = program("find(name) else 0 == 5");
    assert_eq!(problems(&said), ["this `else` gives the answer of a comparison @ find(name) else 0 == 5"]);
    assert_eq!(
        helps(&said),
        [
            "all that follows `else` is its default: put brackets round the rest, as `(find(name) else 0) == 5`"
        ]
    );
    for fine in ["(find(name) else 0) == 5", "ready else len(name) == 5"] {
        assert_eq!(problems(&program(fine)), Vec::<String>::new(), "{fine}");
    }
}

/// Every name declared in the standard library, used without an import: an import that's told to
/// be written is one a program can write, and with it the name is no longer one that doesn't exist.
#[test]
fn an_import_a_hint_says_to_write_works() {
    let std = concat!(env!("CARGO_MANIFEST_DIR"), "/../syntax/src/stdlib");
    let mut names = std::collections::BTreeSet::new();
    for file in std::fs::read_dir(std).unwrap() {
        let path = file.unwrap().path();
        if path.extension().is_none_or(|extension| extension != "fen") {
            continue;
        }
        let source = std::fs::read_to_string(path).unwrap();
        for line in source.lines() {
            let line = line.strip_prefix("export ").unwrap_or(line);
            let declared = ["def ", "struct ", "enum ", "error ", "interface ", "type "]
                .iter()
                .find_map(|keyword| line.strip_prefix(keyword));
            let name = declared.unwrap_or("").split(|c: char| !c.is_alphanumeric() && c != '_').next();
            names.extend(name.filter(|name| !name.is_empty()).map(str::to_owned));
        }
    }
    let mut imports = 0;
    for name in names {
        let using = format!("def main(stdout: Stdout):\n    _ = {name}\n");
        for help in helps(&using) {
            let Some((_, import)) = help.split_once("like `from ") else { continue };
            let import = import.trim_end_matches('`');
            let found = problems(&format!("from {import}\n\n{using}"));
            let refused = [" doesn't exist", " for the standard library", " has nothing called"];
            assert!(
                !found.iter().any(|each| refused.iter().any(|refused| each.contains(refused))),
                "{found:?}"
            );
            imports += 1;
        }
    }
    assert!(imports > 100, "{imports}");
}

/// A name a `type` line gives, or an interface's, where a value goes: it exists, and isn't one.
#[test]
fn a_name_for_a_type_is_no_value() {
    let declared = "type Names = list[str]\ntype Pair = int | str\ntype Hero = Unit\ntype Held = Names\n\
                    type Rule = (int) -> bool\n\ninterface Named:\n    def called(self) -> str\n\n\
                    struct Unit:\n    hp = 1\n";
    let told = |value: &str| {
        let source = format!("{declared}\ndef main(stdout: Stdout):\n    stdout.print({value})\n");
        (problems(&source), helps(&source))
    };
    for (value, problem, help) in [
        (
            "Names()",
            "`Names` is a name for the type `list[str]`, not a value @ Names",
            "make an empty one with `list[str]()`",
        ),
        (
            "Pair(1)",
            "`Pair` is a name for the type `int | str`, not a value @ Pair",
            "a value is written as one of its types, with nothing around it",
        ),
        ("Hero()", "`Hero` is a name for the type `Unit`, not a value @ Hero", "make one with `Unit(...)`"),
        (
            "Held",
            "`Held` is a name for the type `list[str]`, not a value @ Held",
            "make an empty one with `list[str]()`",
        ),
        (
            "Rule",
            "`Rule` is a name for the type `(int) -> bool`, not a value @ Rule",
            "it goes where a type does, as `value: Rule`",
        ),
        (
            "Named()",
            "`Named` is an interface, not a value @ Named",
            "make a value of a type that has its methods, as `Unit(...)` for a `struct Unit:`",
        ),
    ] {
        assert_eq!(told(value), (vec![problem.to_owned()], vec![help.to_owned()]));
    }
}

/// What an import that failed would have brought in is said to be missing once, there.
#[test]
fn a_name_whose_import_failed_is_told_of_once() {
    let program = "from std.concurrent import channel, Receiver\n\ndef take(from_: Receiver[int]) -> Receiver[int]:\n    \
        return from_\n\ndef main():\n    ends, into = channel[int](4)\n    _ = ends\n    _ = into\n";
    let told = problems(program);
    let first: Vec<&str> = told.iter().filter_map(|problem| problem.split(" @ ").next()).collect();
    assert_eq!(
        first,
        [
            "`std.concurrent` has nothing called `Receiver`",
            "this lends a Channel[int] for a block, so it's used in a `with`"
        ]
    );
}

/// A `for ref` over copies is refused, and a `ref` case over one of them says nothing more.
#[test]
fn a_ref_case_over_what_a_refused_loop_gives_says_nothing_more() {
    let program = "enum State:\n    Open\n    Held(by: list[int])\n\ndef free(ref tasks: dict[int, State]):\n    \
        for ref task in tasks.values():\n        match task:\n            case .Held(ref by): by.clear()\n            \
        case _: pass\n\ndef main():\n    pass\n";
    let told = problems(program);
    let first: Vec<&str> = told.iter().filter_map(|problem| problem.split(" @ ").next()).collect();
    assert_eq!(first, ["`for ref` can't change what `.values()` gives: each is a copy"]);
}

/// One `mut` or `ref` missing, however many lines need it, and the same of a name never made and of a
/// type parameter's bound.
#[test]
fn what_one_word_cures_is_told_once() {
    let once = [
        (
            "def main():\n    total = 0\n    total += 1\n    total += 2\n    total = 3\n",
            "`total` isn't mut @ total",
        ),
        (
            "def add(names: list[str]):\n    names.append(\"a\")\n    names.append(\"b\")\n",
            "`names` isn't `ref` @ names",
        ),
        (
            "def main(stdout: Stdout):\n    total += 1\n    total += 2\n    stdout.print(total)\n",
            "`total` doesn't exist yet @ total",
        ),
        ("def twice[T: Number](n: T) -> T: return n + n * n\n", "`Number` isn't an interface @ Number"),
    ];
    for (text, problem) in once {
        assert_eq!(problems(text), [problem], "{text}");
    }
    let helped = [
        (
            "def main(stdout: Stdout):\n    total += 1\n    stdout.print(total)\n",
            "make it on a line above this one, as `mut total = ...`",
        ),
        (
            "def twice[T: Number](n: T) -> T: return n + n\n",
            "write one that says what a number does here, as `interface Number:` with a `def +(self, other: Self) -> Self` under it",
        ),
        ("def main():\n    launch_all()\n", "write it, as `def launch_all(...):`, or check the spelling"),
        ("error Lost:\n    pass\n\ndef find() fails Lost:\n    fail Lost\n", "make one with `Lost()`"),
        (
            "def first(names: list[str], n: int?) -> str:\n    if n == None: return \"\"\n    return names[n]\n",
            "`n == None` above only compares: a check that's known after it is written `n is None`",
        ),
    ];
    for (text, help) in helped {
        assert_eq!(helps(text), [help], "{text}");
    }
}

/// A type that's refused would have said whether what's given goes together, so that isn't told too.
#[test]
fn what_a_refused_type_holds_isnt_told_of_as_a_mix() {
    let program = |body: &str| {
        format!(
            "interface Shape:\n    def area(self) -> float\n\n\
             struct Disc:\n    size: float\n\n    def area(self) -> float: return self.size\n\n\
             struct Tile:\n    side: float\n\n    def area(self) -> float: return self.side\n\n{body}"
        )
    };
    let refused = [
        ("SHAPES: list[Shape] = [Disc(1), Tile(2)]\n", "`Shape` is an interface, not a type @ Shape"),
        (
            "def main():\n    _shapes: list[Shape] = [Disc(1), Tile(2)]\n",
            "`Shape` is an interface, not a type @ Shape",
        ),
        (
            "def main():\n    _shapes: dict[str, Nope] = {\"a\": Disc(1), \"b\": Tile(2)}\n",
            "`Nope` isn't a type @ Nope",
        ),
    ];
    for (body, problem) in refused {
        assert_eq!(problems(&program(body)), [problem], "{body}");
    }
    // One with a type that's known is told of as before.
    let mixed = program("def main():\n    _shapes = [Disc(1), Tile(2)]\n");
    assert_eq!(problems(&mixed), ["this list mixes a Disc and a Tile @ [Disc(1), Tile(2)]"]);
    assert_eq!(
        helps("def first[T](items: list[T]) -> T | None:\n    return items[0] if len(items) > 0 else None\n"),
        ["write `T?`: an optional says it can be missing"]
    );
}

/// A failure kept in a name is told once, with the call that made it, and not at each line that
/// uses the name.
#[test]
fn a_failure_kept_in_a_name_is_told_where_its_made() {
    let kept = "def main(stdout: Stdout):\n    count = int.parse(\"3\")\n    if count > 2: stdout.print(count)\n    total = count + 1\n    stdout.print(total)\n";
    let help = "`count` holds what `int.parse(\"3\")` gives, which can fail: write `int.parse(\"3\")?` there to pass the failure up, or handle it there with `except why:` and a block that uses `why`";
    assert_eq!(problems(kept), ["this is the result of something that can fail @ count"]);
    assert_eq!(helps(kept), [help]);
    // On a `match`'s last line it's told there, and not over the whole `match`.
    let last = "error Lost:\n    pass\n\ndef find(at: int) fails Lost:\n    if at > 1: fail Lost()\n\ndef main(stdout: Stdout):\n    match 1:\n        case 1: stdout.print(1)\n        case _: find(2)\n";
    assert_eq!(problems(last), ["this can fail, but nothing handles it @ find(2)"]);
}

/// What's read from a dict with `get` is a copy, so changing it is told where to change instead.
#[test]
fn a_copy_got_from_a_dict_names_its_place() {
    let text = "struct Item:\n    stock: int\n\nstruct Shop:\n    items: dict[str, Item]\n\n    def sell(ref self, sku: str):\n        item = self.items.get(sku)\n        if item is None: return\n        item.stock -= 1\n";
    assert_eq!(
        helps(text),
        [
            "to change `self`: write to `self.items[sku].stock`, or name the place with `ref item = self.items[sku]`"
        ]
    );
}

/// A default that says its type has the type before it taken out, and keeps its enum's name, which
/// is then all that says it.
#[test]
fn a_default_whose_type_isnt_needed_keeps_its_enums_name() {
    let level = "enum Level:\n    Low\n    High\n\n";
    let told = "`level` takes its type from its default, so `: Level` isn't needed @ Level";
    let field = format!("{level}struct Task:\n    level: Level = Level.Low\n");
    assert_eq!(problems(&field), [told]);
    let param = format!("{level}def ranked(level: Level = Level.Low) -> Level: return level\n");
    assert_eq!(problems(&param), [told]);
}

/// Where one of std's values comes from, and what a program's own type of a capability's name hides.
#[test]
fn a_clock_is_where_the_time_is_told_to_come_from() {
    let told = [
        (
            "from std.time import Instant\n\ndef main():\n    _ = Instant.now()\n",
            "a clock gives one: write `clock.now()`, and take `clock: Clock` in `main`'s parameters",
        ),
        (
            "from std.time import Time\n\ndef main():\n    _ = Time.now()\n",
            "a clock says what time it is: write `clock.time()`, and take `clock: Clock` in `main`'s parameters",
        ),
        (
            "interface Clock:\n    def now(self) -> int\n\ndef main(clock: Clock):\n    _ = clock.now()\n",
            "the `Clock` here is this program's own, and hides the one `main` is given: give it another name",
        ),
        (
            "def main(stdout: Stdout):\n    ages = {\"a\": 1}\n    stdout.print(next(iter(ages)))\n",
            "a `for` takes the items one at a time: for the first alone, write a `for` with a `return` or a `break` in it, or `items[0]` for a list's and `list(ages)[0]` for a dict's",
        ),
    ];
    for (text, help) in told {
        assert_eq!(helps(text), [help], "{text}");
    }
}

/// A name one module of std exports is imported by `fennec fix`: in the line the file has for that
/// module, or on a new one under its last import.
#[test]
fn a_missing_import_is_a_fix() {
    let use_it = "def main(stdout: Stdout):\n    stdout.print(Counter.of([1, 1]))\n";
    let fixed = |text: &str| {
        let Ok(Err(problems)) = found_in(text) else { return None };
        fennec_syntax::apply_fixes(text, 0, &problems)
    };
    let from = "from std.collections import Deque\nfrom std import json\n\nONE = json.dumps(1)\n\n";
    let expected = from.replace("Deque", "Deque, Counter");
    assert_eq!(fixed(&format!("{from}{use_it}")), Some(format!("{expected}{use_it}")));
    let other = "from std import json\n\nONE = json.dumps(1)\n\n";
    let expected = other.replace("json\n\nONE", "json\nfrom std.collections import Counter\n\nONE");
    assert_eq!(fixed(&format!("{other}{use_it}")), Some(format!("{expected}{use_it}")));
    assert_eq!(fixed(use_it), None);
}

/// A case written by a name that isn't there is told once, and not again as one that's left out.
#[test]
fn a_misspelled_case_isnt_told_of_as_left_out() {
    let text = "enum Color:\n    Red\n    Blue\n\ndef shown(color: Color) -> int:\n    match color:\n        case .Red: return 1\n        case .Bleu: return 2\n";
    let said = problems(text);
    assert_eq!(said.len(), 1, "{said:?}");
    assert!(said.iter().all(|one| one.starts_with("`Color` has no case called `Bleu`")), "{said:?}");
}

/// What gives back nothing, what can't change at all, and how many a builtin takes, each told once
/// and with what to write.
#[test]
fn what_gives_nothing_and_what_never_changes_say_so() {
    let told = [
        (
            "mut xs = [3, 1]\n    xs.sort().reverse()",
            "this calls `reverse` on what gives back nothing @ xs.sort().reverse()",
            "call each on a line of its own",
        ),
        (
            "text = \"abc\"\n    text[0] = \"x\"",
            "a `str` can't be changed in place @ text[0]",
            "make a new one and give it to `text`, as `text = \"x\" + text[1:]`",
        ),
        (
            "stdout.print(round(2.5, 1, 3))",
            "`round` takes 1 to 2 arguments, but this gives it 3 @ 3",
            "it's written `round(x: float) -> int` or `round(x: float, places: int) -> float`",
        ),
    ];
    for (line, problem, help) in told {
        let text = format!("def main(stdout: Stdout):\n    {line}\n");
        assert_eq!(problems(&text), [problem], "{line}");
        assert_eq!(helps(&text), [help], "{line}");
    }
}
