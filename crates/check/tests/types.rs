//! Types in expressions: conditions are bools, ints and floats don't mix, operators work on
//! the types they're defined for, and indexing, slicing and looping fit what's indexed.

use crate::{helps, in_main, in_main_after, problems};

#[test]
fn conditions_need_bools() {
    let program = "
        def nothing():
            pass

        def main(stdout: Stdout):
            items = [1]
            if items:
                pass
            while 'text':
                pass
            assert {1}
            stdout.print(1 if {} else 2, (1, 2) and True, True or 2.5, not None)
            stdout.print([n for n in items if n], nothing() and True)
            if True and 1 > 0 or not False:
                pass
    ";
    assert_eq!(
        problems(program),
        [
            "`if` needs a bool, but this is a list @ items",
            "`while` needs a bool, but this is a str @ 'text'".replace('\'', "\"").as_str(),
            "`assert` needs a bool, but this is a set @ {1}",
            "`if` needs a bool, but this is a dict @ {}",
            "`and` needs a bool, but this is a tuple @ (1, 2)",
            "`or` needs a bool, but this is a float @ 2.5",
            "`not` needs a bool, but this is a None @ not None",
            "`if` needs a bool, but this is an int @ n",
            "`and` needs a bool, but this is nothing @ nothing()",
        ]
    );
}

#[test]
fn truthiness_hints_say_what_to_write() {
    let program = "
        from std.collections import Deque

        def main(stdout: Stdout):
            maybe = [1].index(1)
            if [1]:
                pass
            if maybe:
                pass
            if 3:
                pass
            stdout.print(not 3)
            items = [1]
            count = len(items)
            mut queue = Deque[int]()
            if count: stdout.print(not items)
            while queue: queue.append(1)
            stdout.print(not queue, not maybe, not [1])
    ";
    assert_eq!(
        helps(program),
        [
            "Fennec has no truthiness: write `len(x) > 0`",
            "Fennec has no truthiness: write `maybe is not None`",
            "Fennec has no truthiness: compare explicitly, like `count > 0`",
            "Fennec has no truthiness: compare explicitly, like `count > 0`",
            "Fennec has no truthiness: write `count != 0`",
            "Fennec has no truthiness: write `len(items) == 0`",
            "Fennec has no truthiness: write `len(queue) > 0`",
            "Fennec has no truthiness: write `len(queue) == 0`",
            "Fennec has no truthiness: write `maybe is None`",
            "Fennec has no truthiness: write `len(x) == 0`",
        ]
    );
}

/// A `bool?` isn't tested with `is not None`, which is true for one that's False. The default goes
/// in brackets where what's round it would take it.
#[test]
fn a_bool_that_might_be_none_is_told_to_give_a_default() {
    let program = r"
        def seen(at: int) -> bool?:
            return at > 2 if at > 1 else None
        def main(stdout: Stdout):
            ready = seen(1)
            if ready: stdout.print(1)
            while seen(2): stdout.print(2)
            stdout.print(not ready, ready and True)
            stdout.print([at for at in [1, 2] if seen(at)])
            assert seen(3)
    ";
    let told = |code: &str| format!("it might be None: give a default, as `{code}`");
    assert_eq!(
        helps(program),
        [
            told("ready else False"),
            told("seen(2) else False"),
            told("(ready else False)"),
            told("(ready else False)"),
            told("(seen(at) else False)"),
            told("seen(3) else False"),
        ]
    );
}

/// What might be None is told that, where it's called, copied with a field changed, or an item in a
/// list that goes where one without goes.
#[test]
fn a_function_a_struct_or_an_item_that_might_be_none_is_told_so() {
    let program = r"
        struct Box:
            size: int
        def twice(n: int) -> int:
            return n * 2
        def worker(at: int) -> ((int) -> int)?:
            return twice if at > 1 else None
        def box(at: int) -> Box?:
            return Box(size=at) if at > 1 else None
        def main(stdout: Stdout):
            work = worker(1)
            stdout.print(work(3), worker(1)(3), copy(box(1), size=3))
            stdout.print([1].index(1)(3))
            sizes: list[int] = [1, None]
            stdout.print(sizes)
    ";
    assert_eq!(
        helps(program),
        [
            "check it first, as `if work is not None:`, or give a default, as `(work else ...)`",
            "give a default, as `(worker(1) else ...)`, or give it a name and check that with `is not None`",
            "give a default, as `box(1) else ...`, or give it a name and check that with `is not None`",
            "only a function can be called: take the `(...)` off to use the value as it is",
            "an item in it might be None: give each a default with `else`, or leave those out, as `[item for item in items if item is not None]`",
        ]
    );
}

/// `not` of something that can fail: one that gives a bool says to deal with the failure first,
/// and one that gives anything else is no bool to begin with.
#[test]
fn not_of_a_result_says_whether_it_holds_a_bool() {
    let program = "
        def positive(text: str) -> bool fails InvalidValue:
            return int.parse(text)? > 0

        def main(stdout: Stdout) fails InvalidValue:
            stdout.print(not positive('1'), not int.parse('1'))
    ";
    assert_eq!(
        problems(program),
        [
            "`not` needs a bool, but this can fail @ not positive(\"1\")",
            "this can fail, but nothing handles it @ int.parse(\"1\")",
        ]
    );
    assert_eq!(
        helps(program),
        [
            "pass the failure up with `?`, or handle it with `except why:` first",
            "`int.parse` can fail with `InvalidValue`: pass it up with `?` from a function that says `fails InvalidValue`, handle it with `except why:` and a block that uses `why`, or give a value in its place with `except`",
        ]
    );
}

#[test]
fn where_rules_are_conditions() {
    let program = "
        struct Player:
            level: int where level
            name = '' where name.len() >= 0
    ";
    assert_eq!(problems(program), ["`where` needs a bool, but this is an int @ level"]);
}

#[test]
fn ints_and_floats_do_not_mix() {
    let program = "
        count = 3
        stdout.print(count + 2.5, 2.5 * count, count / 2, 7 // 2 + 1, 2.0 ** 2.0, -count, -2.5)
        mut total = 0
        total += 1.5
    ";
    assert_eq!(
        in_main(program),
        [
            "can't mix int and float in `+` @ count + 2.5",
            "can't mix int and float in `*` @ 2.5 * count",
            "can't mix int and float in `+` @ total += 1.5",
        ]
    );
    let program = "
        count = 1
        half = 7 / 2
        stdout.print(half + 1, half + count)
    ";
    assert_eq!(in_main(program), ["can't mix int and float in `+` @ half + count"]);
}

/// A whole number written out is a `float` wherever one goes: a declared type, an argument, a default,
/// a return, an item, the other side of an operator or of a one-line `if`, and a `case`.
#[test]
fn a_whole_number_written_out_is_a_float_where_one_goes() {
    let program = "
        struct Spot:
            y: float
            x: float = 0

            def *(self, by: float) -> Spot:
                return Spot(x=self.x * by, y=self.y * by)

        LIMIT: float = 10

        def near(distance: float, by: float = 2) -> float:
            if distance > 5 or 5 == distance: return 0
            return -(1 + 2) * distance / by - LIMIT

        def named(distance: float) -> str:
            return match distance:
                case 5: 'five'
                case _: 'other'

        def main(stdout: Stdout):
            spot = Spot(y=3) * 2
            mut speed = 16.0 / 9
            speed += 1
            path: list[float] = [1, 2.5, -3]
            grid: dict[str, (float, float)] = {'a': (1, 2)}
            stdout.print(spot, speed, path, grid, 9 / 16.0, near(4, by=3), named(1), 3 in path)
            stdout.print([0, speed], [0.5, 1], max(0, speed), 0 if speed < 1 else speed, sum(path, start=1))
            slots: list[float] = [0 for _ in range(3)]
            stdout.print(slots == [0, 0, 0])
    ";
    assert_eq!(problems(program), Vec::<String>::new());
    let refused = "
        def main(stdout: Stdout):
            count = 3
            speed: float = count
            whole: int = 2.0
            big: float = 9_007_199_254_740_993
            stdout.print(speed, 2.5 * count, whole, big, [0.5, count])
    ";
    assert_eq!(
        problems(refused),
        [
            "`speed` should be a float, but this is an int @ count",
            "`whole` should be an int, but this is a float @ 2.0",
            "9007199254740993 is too big to be exact as a float @ 9_007_199_254_740_993",
            "can't mix int and float in `*` @ 2.5 * count",
            "this list mixes a float and an int @ [0.5, count]",
        ]
    );
}

/// A number written out beside an `f32` is one, whole or not, and before it or after: one held in a
/// name isn't.
#[test]
fn a_number_written_beside_an_f32_is_one() {
    let taken = "
        def main(stdout: Stdout):
            size: f32 = 3
            sizes: list[f32] = [size, 1, 2.5]
            others: list[f32] = [1, 2.5, size]
            stdout.print(sizes, others, [size, 1], [0.5, size], {\"a\": 1, \"b\": size})
            stdout.print(size if size > 2 else 1, 0.5 if size > 2 else size)
    ";
    assert_eq!(problems(taken), Vec::<String>::new());
    let refused = "
        def main(stdout: Stdout):
            size: f32 = 3
            wide = 2.5
            stdout.print([size, wide], [0.5, wide, size])
    ";
    assert_eq!(
        problems(refused),
        [
            "this list mixes an f32 and a float @ [size, wide]",
            "this list mixes a float and an f32 @ [0.5, wide, size]",
        ]
    );
}

/// `u8(x)` makes an integer of another size this one, and `int(x)` and `float(x)` take any integer
/// size; text goes through `.parse`, so `u8(text)` says so.
#[test]
fn sized_integers_convert_when_written_out() {
    let program = "
        def sizes(stdout: Stdout, small: i32, byte: u8, text: str):
            stdout.print(u8(small), i16(byte), int(byte) + 1, float(small) * 0.5, u8(255), i8(-128))
            stdout.print(u8(text), u8(1.5), u8(300), i8(-129))
    ";
    assert_eq!(
        problems(program),
        [
            "`u8(...)` converts an integer, not a str @ text",
            "`u8(...)` converts an integer, not a float @ 1.5",
            "300 doesn't fit in u8 @ 300",
            "-129 doesn't fit in i8 @ -129",
        ]
    );
    let helps = helps("def f(stdout: Stdout, text: str):\n    stdout.print(u8(text), u8(1.5))\n");
    assert_eq!(
        helps,
        [
            "read the text with `u8.parse`, as `u8.parse(text)?`",
            "make it a whole number first: `u8(round(x))` or `u8(int(x))`"
        ]
    );
}

/// `f32(x)` of a float written out past an `f32`'s largest is an error, as `u8(300)` is, where one
/// a little past the largest that rounds back to it isn't, written in the call or for an `f32`.
#[test]
fn an_f32_of_a_float_written_out_too_big_is_an_error() {
    let program = "
        def sizes(stdout: Stdout, wide: float):
            edge: f32 = 3.4028235e38
            stdout.print(f32(wide), f32(3.4028235e38), f32(-3.4028235e38), edge)
            stdout.print(f32(1e39), f32(-3.5e38))
    ";
    assert_eq!(problems(program), ["1e39 doesn't fit in f32 @ 1e39", "-3.5e38 doesn't fit in f32 @ -3.5e38"]);
    let helps = helps("def f(stdout: Stdout):\n    stdout.print(f32(1e39))\n");
    assert_eq!(
        helps,
        ["an f32 holds -3.4028235e+38 to 3.4028235e+38: write one in that range, or use `float`"]
    );
}

/// `i64(x)` and `f64(x)` are `int(x)` and `float(x)`, by the names of their sizes, as language.md
/// writes widening (#2307): the same conversions, and the same mistakes.
#[test]
fn i64_and_f64_convert_as_int_and_float_do() {
    let program = "
        def sizes(stdout: Stdout, small: u8, half: f32, text: str, items: list[int]):
            wide: int = i64(small)
            precise: float = f64(half)
            read: int = i64(text)?
            stdout.print(wide, precise, read, i64(3.9), f64(small))
            stdout.print(i64(items), f64(items))
    ";
    assert_eq!(
        problems(program),
        [
            "`i64(...)` converts a number, and never fails: text is read with `int.parse(text)`, which can @ text",
            "`i64` converts a number, not a list[int] @ items",
            "`f64` converts a number, not a list[int] @ items",
        ]
    );
}

/// What `int(...)` and `float(...)` given what they can't convert say to write instead: a list or
/// set of text is read item by item with `.parse`, one of anything else converted item by item,
/// and lone text's fix writes `.parse` over the name alone, keeping the text and the `?`.
#[test]
fn a_conversion_given_what_it_cant_convert_says_what_to_write() {
    let program =
        "def main(stdout: Stdout):\n    stdout.print(int([1.5]), int(['1']), float({2}), float({'2'}))\n";
    assert_eq!(
        helps(program),
        [
            "convert each item, as `[int(item) for item in items]`",
            "read each item with `.parse`, as `[int.parse(item)? for item in items]`",
            "convert each item, as `[float(item) for item in items]`",
            "read each item with `.parse`, as `[float.parse(item)? for item in items]`",
        ]
    );
    let source = "def main(stdout: Stdout) fails InvalidValue:\n    text = \"1\"\n    stdout.print(int(text)?, float(text)?)\n";
    let module = fennec_syntax::parse(source).expect("it parses");
    let diagnostics = fennec_check::check(&module).expect_err("int(text) is refused");
    assert_eq!(
        fennec_syntax::apply_fixes(source, 0, &diagnostics).as_deref(),
        Some(
            "def main(stdout: Stdout) fails InvalidValue:\n    text = \"1\"\n    stdout.print(int.parse(text)?, float.parse(text)?)\n"
        )
    );
}

/// A program using an `f32` or a `u64` checks all the way to where it's built.
#[test]
fn f32_and_u64_check_to_run() {
    let source = "def main(stdout: Stdout):\n    mut speed: f32 = 1.5\n    speed += 1.0\n    big: u64 = 3\n    stdout.print(speed, big)\n";
    let mut module = fennec_syntax::parse(source).expect("it parses");
    assert!(fennec_check::check_to_run(&mut module).is_ok());
}

/// A number literal takes the size it goes into, checked to fit: a name's declared type, a
/// parameter, a return, the other side of an operator, and what `+=` changes. With nothing to go
/// by, it's an `int` or a `float` as before.
#[test]
fn literals_take_the_size_they_go_into() {
    let program = "
        def scaled(by: f32) -> f32:
            return by * 2.0

        def first(stdout: Stdout) -> u8:
            mut pixel: u8 = 255
            pixel -= 1
            low: i8 = -128
            speed: f32 = 1.5
            stdout.print(scaled(0.5), 3 * low, low < 0, 0 == pixel, speed + 1.0, pixel >> 1)
            count = 3
            stdout.print(count + 1, 1.5 * 2.0)
            return 7

        def too_big(stdout: Stdout) -> u16:
            over: u8 = 256
            under: u8 = -1
            low: i8 = -129
            huge: f32 = 1e39
            whole: f32 = 16_777_217
            stdout.print(over, under, low, huge, whole)
            return 70000
    ";
    assert_eq!(
        problems(program),
        [
            "256 doesn't fit in u8 @ 256",
            "-1 doesn't fit in u8 @ -1",
            "-129 doesn't fit in i8 @ -129",
            "1000000000000000000000000000000000000000 is too big for an f32 @ 1e39",
            "16777217 is too big to be exact as an f32 @ 16_777_217",
            "70000 doesn't fit in u16 @ 70000",
        ]
    );
}

/// Numbers written out and joined by arithmetic take the size they go into, as one alone does:
/// `16.0 / 9.0` where an `f32` goes is worked out in `f32`, wherever it goes and however deep, on a
/// type's own operator's right, beside a sized number in `min` and `max` and after `else`, and
/// each number is checked to fit, beside a sized number too. A whole number in a sum of floats is
/// one, and a sum with a name in it takes its size from the name.
#[test]
fn sums_of_literals_take_the_size_they_go_into() {
    let program = "
        def scaled(by: f32) -> f32:
            return by * (1.0 + 0.5)

        def main(stdout: Stdout):
            aspect: f32 = 16.0 / 9.0
            back: f32 = -(1.5 + 2.0) * 2.0
            mut level: u8 = 200 + 55
            level -= 2 * 3
            low: i8 = -(64 // 2) - 1
            stdout.print(aspect, back, level, low, scaled(2.0 ** 3.0 - 1.0), aspect * (1.0 / 3.0))
            sized: list[f32] = [16.0 / 9.0, 0.5 - 0.25]
            stdout.print(sized)

        struct Velocity:
            x: f32 = 0.0

            def *(self, scale: f32) -> Velocity:
                return Velocity(x=self.x * scale)

        def beside(stdout: Stdout, speed: f32, found: f32?):
            fast = Velocity(x=1.5) * (1.0 / 3.0)
            picked: f32 = found else 16.0 / 9.0
            stdout.print(fast.x, max(speed, 1.0 / 3.0), min(-(0.5 + 0.25), speed), picked)

        def refused(stdout: Stdout):
            count = 9
            mixed: f32 = 16.0 / count
            huge: f32 = 1e39 * 2.0
            over: u8 = 256 - 1
            stdout.print(mixed, huge, over)
    ";
    assert_eq!(
        problems(program),
        [
            "can't mix int and float in `/` @ 16.0 / count",
            "1000000000000000000000000000000000000000 is too big for an f32 @ 1e39",
            "256 doesn't fit in u8 @ 256",
        ]
    );
}

/// Only `min` and `max` give a number written beside a sized one that one's size: any other
/// builtin takes it as written, so `zip`'s complaint about it says `int`.
#[test]
fn only_min_and_max_size_a_literal_by_the_number_beside_it() {
    assert_eq!(
        in_main("level = u8(3)\nstdout.print(max(level, 300), zip(level, 1))"),
        ["300 doesn't fit in u8 @ 300", "can't loop over a u8 @ level", "can't loop over an int @ 1"]
    );
}

/// A number written out after `else` takes the size of the optional it stands in for, as a field's
/// default does where a struct's generated `deserialize` fills it in, and so it does where the
/// optional is a name known to be `None` (#2588); and an `f32` can be saved.
#[test]
fn an_else_default_takes_the_optionals_size() {
    let program = "
        from std import json

        struct Reading:
            level: f32 = 0.5

        def shown(stdout: Stdout, found: f32?, small: u8?):
            level: f32 = found else 0.25
            stdout.print(level, small else 7, json.dumps(Reading()))
            stdout.print(small else 300)

        def known(stdout: Stdout):
            found: f32? = None
            tiny: u8? = None
            level: f32 = found else 0.25
            stdout.print(level, tiny else 7, tiny else 301)
    ";
    assert_eq!(problems(program), ["300 doesn't fit in u8 @ 300", "301 doesn't fit in u8 @ 301"]);
}

/// A number literal takes the size a type's own operator takes on its right, as `velocity * 2.0`
/// and `velocity *= 2.0` do for `def *(self, scale: f32)`, the size of what's beside it in `min`
/// and `max`, and the size a `case` matches, `assert ... fails` too. One that doesn't fit is still
/// reported.
#[test]
fn literals_take_the_size_of_operators_min_max_and_cases() {
    let program = "
        struct Velocity:
            x: f32 = 0.0

            def *(self, scale: f32) -> Velocity:
                return Velocity(x=self.x * scale)

        error TooFast:
            speed: f32

        def check(speed: f32) fails TooFast:
            if speed > 9.5: fail TooFast(speed)

        def named(speed: f32) -> str:
            match speed:
                case 0.5: return \"slow\"
                case _: return \"other\"

        def main(stdout: Stdout):
            mut velocity = Velocity(x=1.5) * 2.0
            velocity *= 0.5
            speed = velocity.x
            stdout.print(min(speed, 2.0), max(-1.0, speed, 0.25), named(speed))
            check(speed) except why:
                case TooFast(speed=10.5): stdout.print(why)
                case _: stdout.print(why)
            stdout.print(velocity * 1e39)

        test \"too fast\":
            assert check(10.5) fails TooFast(speed=10.5)
    ";
    assert_eq!(problems(program), ["1000000000000000000000000000000000000000 is too big for an f32 @ 1e39"]);
}

/// A set, dict or tuple literal written where one holding sized numbers goes takes their sizes,
/// each number checked to fit, as a list literal's items are.
#[test]
fn sized_numbers_fit_in_sets_dicts_and_tuples_too() {
    let program = "
        def main(stdout: Stdout):
            pixels: set[u8] = {1, 255}
            names: dict[str, u8] = {'a': 200}
            keyed: dict[u8, i16] = {7: -3}
            pair: (u8, int) = (250, 1)
            pairs: list[(u8, f32)] = [(9, 1.5)]
            over: set[u8] = {1, 300}
            wide: dict[str, u8] = {'b': 256}
            low: (i8, int) = (-129, 1)
            stdout.print(pixels, names, keyed, pair, pairs, over, wide, low)
    ";
    assert_eq!(
        problems(program),
        ["300 doesn't fit in u8 @ 300", "256 doesn't fit in u8 @ 256", "-129 doesn't fit in i8 @ -129"]
    );
}

/// A field, a parameter or a name whose type is refused is one mistake: an empty collection that goes
/// there has nothing to say what it holds, and isn't told so.
#[test]
fn what_goes_where_a_refused_type_is_isnt_a_mistake_too() {
    let program = "
        struct Store:
            recent: dict[str, int?]

        def kept(items: dict[str, int?]) -> int:
            return len(items)

        def main(stdout: Stdout):
            mut store = Store(recent={})
            store.recent = {}
            empty = {}
            stdout.print(store.recent, kept({}), kept(empty))
    ";
    assert_eq!(problems(program), ["a dict can't hold optional values @ dict[str, int?]"; 2]);
}

/// A name that doesn't exist is one mistake, wherever its value goes next: a name with a type written
/// keeps it, and one without stays unknown. Nothing's said of ordering it, saving it, or which of a
/// type's operators it was meant for.
#[test]
fn an_unknown_name_is_told_once_wherever_it_goes() {
    let program = "
        from std import json

        enum Light:
            On
            Off

        enum Other:
            Off

        struct Job:
            run: (Nothing) -> int

        struct Length:
            n: float

            def -(self, other: Length) -> Length:
                return Length(self.n - other.n)

            def -(self, other: float) -> float:
                return self.n - other

        struct Entry:
            tags = nowhere

        def typed() -> Light:
            last: Light? = nowhere
            return last else .Off

        def slow(ref speed: float):
            speed = 1.5

        def later() -> float:
            mut speed = nowhere
            speed = 7
            slow(ref speed)
            return speed

        def ordered(size: float) -> bool:
            return (nowhere, size) < (size, size) or max([(size, nowhere)]) == (size, size)

        def apart(first: Length) -> Length:
            length = nowhere
            return first - length

        def saved() -> str:
            return json.dumps([Entry()])

        def loaded(text: str) -> Entry fails ParseError:
            return json.loads[Entry](text)?

        def lit() -> bool:
            held = nowhere
            return held[.Off] == .Off or .Off in held or held in [.On, .Off]

        def kept(light: Nothing) -> int:
            return Job(run=(n) => n + 1).run(1)

        def keep() -> int:
            return kept(.Off)

        def grow(ref size: int):
            size += 1

        def grown() -> int:
            held = nowhere
            return held.modify(1, grow) else 0

        def paired() -> list[(int, str) | bool]:
            return [(nowhere, \"one\"), True]
    ";
    let mut told = problems(program);
    told.sort();
    let mut once = vec!["`Nothing` isn't a type @ Nothing"; 2];
    once.extend(["`nowhere` doesn't exist @ nowhere"; 9]);
    once.sort_unstable();
    assert_eq!(told, once);
}

/// Each sized number type is a type of its own: `i64` is `int` and `f64` is `float`, and sizes
/// never mix, with each other or with `int` and `float`, until one side is converted.
#[test]
fn sized_numbers_mix_only_with_their_own_size() {
    let program = "
        def same(stdout: Stdout, small: i32, other: i32, single: f32, wide: i64, count: int, double: f64, real: float) -> i32:
            whole = small + other * small // other % small - small ** other
            bits = small & other | small << other
            half = single / single - single
            both = wide + count
            reals = double * real
            stdout.print(bits, half, both, reals, small < other, -small, -single)
            return whole

        def mixed(stdout: Stdout, small: i32, wide: i64, byte: u8, single: f32, double: float, count: int):
            stdout.print(small + wide, byte - small, single * double, count + small)
            stdout.print(small < wide, small & wide, small / small + 0.5, -byte, small == count)
            stdout.print(byte << count, small >> byte, count == double, byte << single)
    ";
    assert_eq!(
        problems(program),
        [
            "can't mix i32 and int in `+` @ small + wide",
            "can't mix u8 and i32 in `-` @ byte - small",
            "can't mix f32 and float in `*` @ single * double",
            "can't mix int and i32 in `+` @ count + small",
            "can't mix i32 and int in `<` @ small < wide",
            "can't mix i32 and int in `&` @ small & wide",
            "can't negate a u8, which is never below 0 @ -byte",
            "`==` compares an i32 with an int, which are never equal @ small == count",
            "`==` compares an int with a float, which are never equal @ count == double",
            "can't mix u8 and f32 in `<<` @ byte << single",
        ]
    );
}

/// A number of one size where another goes is told what converts it, and whether that can stop the
/// program. A shift of a number written out is converted before it's shifted, as `u64(1 << 63)`
/// would stop: `1 << 63` is a negative int.
#[test]
fn a_number_where_another_size_goes_says_what_converts_it() {
    let can_stop = |to: &str| {
        format!("convert it with `{to}(...)`, which stops the program where the number doesn't fit")
    };
    let given = |to: &str, value: &str| {
        helps(&format!(
            "def f(n: int, x: float, byte: u8, small: i8, wide: u32, big: u64, half: f32):\n    a: {to} = {value}\n"
        ))
    };
    for (to, value) in
        [("u64", "n"), ("u8", "n + 1"), ("int", "big"), ("u8", "small"), ("i8", "byte"), ("u64", "small")]
    {
        assert_eq!(given(to, value), [can_stop(to)], "{to} = {value}");
    }
    let never = "numbers of different sizes never mix on their own";
    for (to, value) in
        [("int", "wide"), ("u64", "byte"), ("i32", "byte"), ("f32", "n"), ("float", "half"), ("f32", "x")]
    {
        assert_eq!(given(to, value), [format!("convert it with `{to}(...)`: {never}")], "{to} = {value}");
    }
    assert_eq!(given("u8", "x"), ["make it a whole number first, as `u8(round(x))`"]);
    assert_eq!(given("int", "half"), ["convert it with int(...), round(...) or math.floor(...)"]);

    let shift = "a shift keeps the size of what it shifts: convert that, as `u64(1) << count`";
    assert_eq!(given("u64", "1 << n"), [shift]);
    assert_eq!(helps("def f(n: int):\n    mut bits = u64(0)\n    bits |= 1 << n\n"), [shift]);
    assert_eq!(helps("def f(n: int, bits: u64) -> bool:\n    return (1 << n) & bits != 0\n"), [shift]);

    let flip = "`~` keeps the size of what it flips: convert that, as `~u8(1)`";
    assert_eq!(given("u8", "~4"), [flip]);
    assert_eq!(helps("def f(byte: u8) -> u8:\n    return byte & ~1\n"), [flip]);
    assert_eq!(
        helps("def f(byte: u8) -> u8:\n    return abs(byte)\n"),
        ["a u8 is never below zero: use it as it is"]
    );
    let signed = "make it an int first, which holds every answer: `abs(int(x))`";
    assert_eq!(helps("def f(small: i16) -> i16:\n    return abs(small)\n"), [signed]);

    assert_eq!(helps("def f(n: int):\n    a: list[u8] = [n, 1]\n"), [can_stop("u8")]);
    assert_eq!(helps("def f(n: int):\n    a: array[u8, 2] = [n, 1]\n"), [can_stop("u8")]);
    assert_eq!(
        helps("def f(ns: list[int]):\n    a: list[u8] = ns\n"),
        ["make each a u8, as `[u8(each) for each in items]`"]
    );
    assert_eq!(
        helps("def f(n: int, x: float):\n    mut a = u8(1)\n    a = n\n    a = x\n"),
        [
            "a name keeps one type: convert it, as `u8(...)`, or use a new name for an int",
            "a name keeps one type: convert it, as `u8(round(...))`, or use a new name for a float",
        ]
    );
}

/// `~` flips the bits of an integer of any size, never a float's.
#[test]
fn tilde_flips_the_bits_of_integers_alone() {
    assert_eq!(
        in_main("small = i32(5)\nsingle = f32(1.5)\nstdout.print(~small, ~single)"),
        ["`~` works on ints, but this is an f32 @ ~single"]
    );
}

#[test]
fn operators_work_on_the_types_they_are_defined_for() {
    let program = "
        stdout.print('a' + 'b', [1] + [2], 'a' + 1, [1] - [2], True + True, 'a' * 2, -'a', -True, 'a' - 'b')
    ";
    assert_eq!(
        in_main(program),
        [
            "can't use `+` on a str and an int @ \"a\" + 1",
            "can't use `-` on a list and a list @ [1] - [2]",
            "can't use `+` on a bool and a bool @ True + True",
            "can't negate a str @ -\"a\"",
            "can't negate a bool @ -True",
            "can't use `-` on a str and a str @ \"a\" - \"b\"",
        ]
    );
}

/// Bytes join with `+`, and no other operator.
#[test]
fn bytes_join_with_plus_alone() {
    assert_eq!(
        in_main("stdout.print(bytes([1]) + bytes([2]), bytes([1]) - bytes([2]))"),
        ["can't use `-` on bytes and bytes @ bytes([1]) - bytes([2])"]
    );
}

#[test]
fn types_define_their_own_operators() {
    let program = "
        struct Money:
            cents: int

            def +(self, other: Money):
                Money(cents=self.cents + other.cents)

            def <(self, other: Money):
                self.cents < other.cents

            def [](self, at: int):
                self.cents

        def main(stdout: Stdout):
            total = Money(cents=1) + Money(cents=2)
            stdout.print(total.cents + 1, total > Money(cents=1), total[0] + 1)
            stdout.print(total + 5, total - total, total['x'])
    ";
    assert_eq!(
        problems(program),
        [
            "the right side of `+` should be a Money, but this is an int @ 5",
            "can't use `-` on a Money and a Money @ total - total",
            "`at` should be an int, but this is a str @ 'x'".replace('\'', "\"").as_str(),
        ]
    );
}

#[test]
fn indexing_fits_what_is_indexed() {
    let program = "
        struct Plain:
            n = 1

        def main(stdout: Stdout):
            items = [1]
            pair = (1, 'a')
            table = {'a': 1}
            stdout.print(items[0] + 1, 'abc'[0] + 'd', pair[0] + 1, pair[1] + 'b', table['a'] + 1)
            stdout.print(items['a'], 'abc'[1.5], Plain()[0], 5[0], {1}[0], (1, 2)['b'])
    ";
    assert_eq!(
        problems(&program.replace('\'', "\"")),
        [
            "an index must be an int, not a str @ \"a\"",
            "an index must be an int, not a float @ 1.5",
            "`Plain` can't be indexed @ Plain()[0]",
            "an int can't be indexed @ 5[0]",
            "a set can't be indexed @ {1}[0]",
            "an index must be an int, not a str @ \"b\"",
        ]
    );
    assert_eq!(
        helps("struct P:\n    n = 1\n\ndef f():\n    P()[0]\n"),
        ["define `def [](self, index: ...)` to index it"]
    );
}

#[test]
fn slicing_fits_what_is_sliced() {
    let program = "
        stdout.print([1, 2][1:], 'abc'[:2] + 'd', (1, 2)[1:], [1]['a':], 5[1:])
    ";
    assert_eq!(
        in_main(&program.replace('\'', "\"")),
        ["a slice position must be an int, not a str @ \"a\"", "an int can't be sliced @ 5[1:]",]
    );
    // What can fail is said as it is before a `.` or a `[0]`.
    let failing = "error Bad:\n    Other\n\ndef items() -> list[int] fails Bad:\n    fail .Other\n\n\
                   def main(stdout: Stdout):\n    stdout.print(items()[1:])\n";
    assert_eq!(problems(failing), ["this is the result of something that can fail @ items()"]);
}

#[test]
fn a_fixed_size_array_holds_exactly_its_size() {
    let program = "
        struct Item:
            name = ''

        struct Bag:
            slots = array[Item?, 3]()
            m: array[float, 4] = [1.0, 0.0, 0.0, 1.0] where all(x >= 0.0 for x in m)

        def bump(ref xs: array[int, 3]):
            for ref x in xs:
                x += 1

        def main(stdout: Stdout):
            mut bag = Bag()
            bag.slots[0] = Item(name='rope')
            bag.slots[-1] = None
            mut xs = array[int, 3]()
            bump(ref xs)
            grid = array[array[int, 2], 2]()
            mut maybe = array[str?, 3]()
            maybe[1] = 'x'
            lists: list[array[int, 3]] = [array[int, 3](), [1, 2, 3]]
            by_name: dict[str, array[float, 2]] = {'a': [1.0, 2.0]}
            picked: array[int, 2]? = [4, 5]
            stdout.print(maybe, lists, by_name, picked)
            stdout.print(xs[2] + 1, len(xs), 2 in xs, xs == array[int, 3](), list(xs), grid[1][0], bag.m[3] * 2.0)
    ";
    assert_eq!(problems(&program.replace('\'', "\"")), Vec::<String>::new());
}

#[test]
fn a_fixed_size_array_refuses_a_wrong_size_or_position() {
    let program = "
        struct Enemy:
            name: str

        def takes(xs: list[int]) -> int:
            return len(xs)

        def main(stdout: Stdout):
            a: array[int, 3] = [1, 2]
            b: array[int, 0] = [1]
            c: array[str, 2] = ['a', 1]
            d = array[Enemy, 2]()
            e = array[int, 3](5)
            mut f = array[int, 3]()
            f[3] = 1
            stdout.print(f[-4], f[-3], takes(f), f[0:2])
            lists: list[array[int, 3]] = [[1, 2]]
    ";
    assert_eq!(
        problems(&program.replace('\'', "\"")),
        [
            "this array holds 3 items, but this list has 2 items @ [1, 2]",
            "an array's size is a whole number of at least 1, written out @ array[int, 0]",
            "this array holds a str, not an int @ 1",
            "an Enemy has no zero to fill an array with @ array[Enemy, 2]()",
            "`array[int, 3]()` fills it with zeros, so it takes nothing @ array[int, 3](5)",
            "this array has 3 items, so there's no item 3 @ 3",
            "this array has 3 items, so there's no item -4 @ -4",
            "`xs` should be a list[int], but this is an array[int, 3] @ f",
            "an array can't be sliced @ f[0:2]",
            "this array holds 3 items, but this list has 2 items @ [1, 2]",
        ]
    );
}

/// `array[T, N]()` fills an array with its item's zero, a sized number's too: 0, or 0.0 for an
/// `f32`, as for `int` and `float`. It said "a u8 has no zero to fill an array with".
#[test]
fn an_array_of_sized_numbers_has_a_zero_to_fill_it_with() {
    let program = "
        def main(stdout: Stdout):
            matrix = array[f32, 16]()
            small = array[u8, 3]()
            stdout.print(matrix, small, array[i8, 2](), array[i16, 2](), array[i32, 2]())
            stdout.print(array[u16, 2](), array[u32, 2](), array[u64, 2]())
    ";
    assert_eq!(problems(program), Vec::<String>::new());
}

/// So does a struct with type parameters, as one without does: it said "a Spot[int] has no zero".
#[test]
fn an_array_of_a_generic_struct_is_filled_with_its_defaults() {
    let program = "
        struct Spot[T]:
            held = list[T]()
            count = 0

        struct Named[T]:
            name: T

        def main(stdout: Stdout):
            mut row = array[Spot[int], 2]()
            row[1].held.append(7)
            stdout.print(row, array[Named[str], 2]())
    ";
    assert_eq!(
        problems(program),
        ["a Named[str] has no zero to fill an array with @ array[Named[str], 2]()"]
    );
}

#[test]
fn loops_go_over_collections() {
    let program = "
        struct Bag:
            items = [1]

            def iter(self):
                for item in self.items:
                    yield item

        struct Plain:
            n = 1

        def main(stdout: Stdout):
            for n in Bag():
                stdout.print(n + 'x')
            for key in {'a': 1}:
                stdout.print(key + 'b')
            for letter in 'abc':
                stdout.print(letter + 'd')
            for n in (1, 2):
                stdout.print(n + 1)
            for n in Plain():
                pass
            for n in 5:
                pass
    ";
    assert_eq!(
        problems(&program.replace('\'', "\"")),
        [
            "can't use `+` on an int and a str @ n + \"x\"",
            "can't loop over a Plain @ Plain()",
            "can't loop over an int @ 5",
        ]
    );
    let help = helps("struct P:\n    n = 1\n\ndef f():\n    for x in P():\n        pass\n");
    assert_eq!(help, ["define `def iter(self)` that yields its items"]);
}

#[test]
fn unpacking_needs_the_right_number_of_values() {
    let program = "
        a, b = (1, 2, 3)
        c, d = 5
        for x, y in [(1, 2, 3)]:
            pass
        e, f = (1, 'a')
        stdout.print(e + 1, f + 'b')
    ";
    assert_eq!(
        in_main(&program.replace('\'', "\"")),
        [
            "can't unpack 3 values into 2 names @ (1, 2, 3)",
            "can't unpack an int into 2 names @ 5",
            "can't unpack 3 values into 2 names @ [(1, 2, 3)]",
        ]
    );
}

#[test]
fn builtins_give_back_the_right_types() {
    let cases = [
        ("len([1]) + 1.0", "can't mix int and float in `+` @ len([1]) + 1.0"),
        ("str(1) + 1", "can't use `+` on a str and an int @ str(1) + 1"),
        ("int(1.5) + 1.0", "can't mix int and float in `+` @ int(1.5) + 1.0"),
        ("int.parse('1') + 1", "this is the result of something that can fail @ int.parse(\"1\")"),
        ("floor(1.5) + 1.0", "can't mix int and float in `+` @ floor(1.5) + 1.0"),
        ("round(1.5) + 1.0", "can't mix int and float in `+` @ round(1.5) + 1.0"),
        ("round(1.5, 1) + int(1)", "can't mix int and float in `+` @ round(1.5, 1) + int(1)"),
        ("float(1) + int(1)", "can't mix int and float in `+` @ float(1) + int(1)"),
        ("sqrt(4.0) + int(1)", "can't mix int and float in `+` @ sqrt(4.0) + int(1)"),
        ("abs(-1) + 1.0", "can't mix int and float in `+` @ abs(-1) + 1.0"),
        ("sum([1.0]) + int(1)", "can't mix int and float in `+` @ sum([1.0]) + int(1)"),
        ("max([1]) + 1.0", "can't mix int and float in `+` @ max([1]) + 1.0"),
        ("min(1, 2) + 1.0", "can't mix int and float in `+` @ min(1, 2) + 1.0"),
        ("sorted([1])[0] + 1.0", "can't mix int and float in `+` @ sorted([1])[0] + 1.0"),
        ("reversed('ab') + 1", "can't use `+` on a str and an int @ reversed(\"ab\") + 1"),
        ("reversed([1])[0] + 1.0", "can't mix int and float in `+` @ reversed([1])[0] + 1.0"),
        ("list({1})[0] + 1.0", "can't mix int and float in `+` @ list({1})[0] + 1.0"),
        ("enumerate(['a'])[0][0] + 1.0", "can't mix int and float in `+` @ enumerate([\"a\"])[0][0] + 1.0"),
        ("enumerate(['a'])[0][1] + 1", "can't use `+` on a str and an int @ enumerate([\"a\"])[0][1] + 1"),
        ("zip([1], ['a'])[0][1] + 1", "can't use `+` on a str and an int @ zip([1], [\"a\"])[0][1] + 1"),
        ("range(3)[0] + 1.0", "can't mix int and float in `+` @ range(3)[0] + 1.0"),
        ("any([True]) + 1", "can't use `+` on a bool and an int @ any([True]) + 1"),
        ("set([1]) + 1", "can't use `+` on a set and an int @ set([1]) + 1"),
        ("PI + int(1)", "can't mix int and float in `+` @ PI + int(1)"),
        ("xs.pop(0) + 1", "this might be None @ xs.pop(0)"),
        ("xs.pop() + 1", "this might be None @ xs.pop()"),
        ("{'a': 1}.keys()[0] + 1", "can't use `+` on a str and an int @ {\"a\": 1}.keys()[0] + 1"),
        ("{'a': 1}.values()[0] + 1.0", "can't mix int and float in `+` @ {\"a\": 1}.values()[0] + 1.0"),
        ("{'a': 1}.items()[0][1] + 1.0", "can't mix int and float in `+` @ {\"a\": 1}.items()[0][1] + 1.0"),
        ("'a'.split()[0] + 1", "can't use `+` on a str and an int @ \"a\".split()[0] + 1"),
        ("'a'.isdigit() + 1", "can't use `+` on a bool and an int @ \"a\".isdigit() + 1"),
        ("Table[str]().values()[0] + 1", "can't use `+` on a str and an int @ Table[str]().values()[0] + 1"),
    ];
    for (expression, expected) in cases {
        let program = format!(
            "from std.math import PI, sqrt, floor\nfrom std.collections import Table\n\ndef main(stdout: Stdout):\n    mut xs = [1]\n    stdout.print({expression})\n"
        );
        assert_eq!(problems(&program), [expected.to_owned()], "{expression}");
    }
}

#[test]
fn optional_results_of_builtins_might_be_none() {
    let cases =
        ["[1].index(1) + 1", "'abc'.find('b') + 1", "{'a': 1}.get('a') + 1", "pool.get(pool.add(1)) + 1"];
    for expression in cases {
        let program = format!(
            "from std.collections import Table\n\ndef main(stdout: Stdout):\n    mut pool = Table[int]()\n    stdout.print({expression})\n"
        );
        let expression = expression.replace('\'', "\"");
        let operand = expression.rsplit_once(" + ").map_or("", |(left, _)| left);
        assert_eq!(problems(&program), [format!("this might be None @ {operand}")], "{expression}");
    }
    assert_eq!(in_main("stdout.print(({'a': 1}.get('a') else 0) + 1)"), Vec::<String>::new());
}

#[test]
fn sum_and_comprehensions_keep_item_types() {
    let program = "
        totals = {n: n * 2.0 for n in [1.0]}
        stdout.print(sum(n * 2 for n in [1]) + 1.0, {n for n in [1]}, totals)
    ";
    assert_eq!(in_main(program), ["can't mix int and float in `+` @ sum(n * 2 for n in [1]) + 1.0"]);
}

#[test]
fn text_repeats_with_its_own_operator() {
    let program = "
        def main(stdout: Stdout):
            repeated = 'ab' * 3
            stdout.print(repeated + 1, 'ab' * 'c', 3 * 'ab')
    ";
    assert_eq!(
        problems(program),
        [
            "can't use `+` on a str and an int @ repeated + 1",
            "the right side of `*` should be an int, but this is a str @ \"c\"",
            "can't use `*` on an int and a str @ 3 * \"ab\"",
        ]
    );
}

/// A `LiteralStr` is text written in quotes in the source, or such text joined with `+`. It goes
/// anywhere a `str` does, but a `str` never goes where one is asked for: an f-string, a `str`
/// made while running, or a name holding a literal that isn't typed `LiteralStr`.
#[test]
fn only_text_written_in_the_source_is_a_literal_str() {
    let program = "
        struct Query:
            sql: LiteralStr
            parts: list[LiteralStr]

        def query(sql: LiteralStr) -> int:
            return len(sql)

        def named() -> LiteralStr:
            return 'select ' + 'name'

        def main(stdout: Stdout):
            name = 'ash'
            kept: LiteralStr = 'select 3'
            mut grown: LiteralStr = 'a'
            grown += ' b'
            stdout.print(query('select 1'), query('select ' + '2'), query(kept), query(grown))
            stdout.print(query(kept + ' where 1'), query(named()), kept.upper(), f'{kept}!')
            stdout.print(Query(sql=named(), parts=['x', 'y' + 'z']).parts[0] + name)
            copied = kept
            stdout.print(query(f'select {name}'), query(name), query(copied), query(kept + name))
            stdout.print(Query(sql='a', parts=['b', name]))
            grown = name
    ";
    let wanted = "`sql` should be a LiteralStr, but this is a str";
    assert_eq!(
        problems(program),
        [
            format!("{wanted} @ f\"select {{name}}\""),
            format!("{wanted} @ name"),
            format!("{wanted} @ copied"),
            format!("{wanted} @ kept + name"),
            "this holds a LiteralStr, not a str @ name".to_owned(),
            "`grown` holds a LiteralStr, so it can't be given a str @ grown".to_owned(),
        ]
    );
}

/// A `list[LiteralStr]` takes only text written in the source at every store, though reading an
/// item gives a `str`: an item set or changed with `+=`, `append`, `insert`, `extend`, a `for ref`
/// over it, a local `ref` into it, and passing it by `ref` where a `list[str]` goes. Text written
/// in the source goes in each way.
#[test]
fn a_literal_str_list_takes_only_literal_text_at_every_store() {
    let program = |change: &str| {
        problems(&format!(
            "def grow(ref items: list[str], text: str):\n    items.append(text)\n\n\
             def main(stdout: Stdout, args: Args):\n    text = 'run' if len(args) > 0 else 'time'\n    \
             mut parts: list[LiteralStr] = ['select ', ' from players']\n{change}    stdout.print(parts[0] + text)\n"
        ))
    };
    let literal = "`part` holds a LiteralStr, so it can't be given a str";
    for (change, refused) in [
        ("    parts[0] = text\n", "this should be a LiteralStr, but this is a str @ text".to_owned()),
        ("    parts[0] += text\n", "this should be a LiteralStr, but this is a str @ text".to_owned()),
        ("    parts.append(text)\n", "`append`'s argument should be a LiteralStr, but this is a str @ text".to_owned()),
        ("    parts.insert(0, text)\n", "`insert`'s argument should be a LiteralStr, but this is a str @ text".to_owned()),
        ("    parts.extend([text])\n", "this holds a LiteralStr, not a str @ text".to_owned()),
        ("    for ref part in parts:\n        part = text\n", format!("{literal} @ part")),
        ("    for ref part in parallel(parts):\n        part = text\n", format!("{literal} @ part")),
        ("    for _, ref part in enumerate(parallel(parts)):\n        part = text\n", format!("{literal} @ part")),
        ("    ref first = parts[0]\n    first = text\n", "`first` holds a LiteralStr, so it can't be given a str @ first".to_owned()),
        (
            "    grow(ref parts, text)\n",
            "`grow` changes `items`, a list[str], so it could put in what this, a list[LiteralStr], can't hold @ parts".to_owned(),
        ),
    ] {
        assert_eq!(program(change), [refused], "{change}");
    }
    let written = "    parts[0] = 'select name'\n    parts[1] += ' where id = 1'\n    parts.append(' limit 1')\n    \
                   parts.insert(0, '')\n    parts.extend([';'])\n    for ref part in parts:\n        part = 'x'\n    \
                   ref first = parts[0]\n    first = 'y'\n";
    assert_eq!(program(written), Vec::<String>::new());
}

/// A `Template`'s pieces are fixed once it's made: outside the standard library, nothing changes
/// its fields, by any store, so its text is only what a t-string wrote. A new one is made instead.
#[test]
fn a_templates_pieces_are_fixed_when_its_made() {
    let program = |change: &str| {
        problems(&format!(
            "def grow(ref items: list[str], text: str):\n    items.append(text)\n\n\
             def main(stdout: Stdout, args: Args):\n    text = 'run' if len(args) > 0 else 'time'\n    \
             mut query: Template[int | str] = t'select name from players where id = {{1}}'\n{change}    stdout.print(len(query.values))\n"
        ))
    };
    let fixed = |field: &str, at: &str| {
        format!("a `Template`'s pieces are fixed when it's made, so its `{field}` can't change @ {at}")
    };
    for (change, at) in [
        ("    query.strings[0] = 'select 1'\n", "query.strings[0]"),
        ("    query.strings[0] += text\n", "query.strings[0]"),
        ("    query.strings.append(text)\n", "query.strings"),
        ("    query.strings.insert(0, text)\n", "query.strings"),
        ("    query.strings.extend([text])\n", "query.strings"),
        ("    for ref piece in query.strings:\n        piece = text\n", "query.strings"),
        ("    ref first = query.strings[0]\n    first = text\n", "query.strings[0]"),
        ("    query.strings = ['select 2']\n", "query.strings"),
    ] {
        let found = program(change);
        assert!(found.first().is_some_and(|first| *first == fixed("strings", at)), "{change}: {found:?}");
    }
    let found = program("    grow(ref query.strings, text)\n");
    assert!(found.contains(&fixed("strings", "query.strings")), "{found:?}");
    assert_eq!(program("    query.values[0] = 2\n"), [fixed("values", "query.values[0]")]);
    assert_eq!(program("    query = t'select name from players where id = {2}'\n"), Vec::<String>::new());
}

/// `t"..."` builds a `Template`, its values checked against what the template's `T` is where it
/// goes, and its text `LiteralStr`s: an f-string is never a `Template`, and one built by hand
/// can't take text made while running.
#[test]
fn a_template_string_checks_its_values_where_it_goes() {
    let program = "
        type SqlValue = int | str

        def count(query: Template[SqlValue]) -> int:
            return len(query.values)

        def main(stdout: Stdout):
            name = 'ash'
            price = 1.5
            kept: Template[SqlValue] = t'select {name} where {price > 1.0}'
            stdout.print(count(t'select {name}, {1}'), count(t'no values'), count(kept))
            stdout.print(t'{name}!'.strings, t'{name:>5}'.format_specs[0])
            stdout.print(count(t'select {price}'), count(f'select {name}'))
            stdout.print(count(Template(strings=[f'{name}'], values=[], expressions=[], format_specs=[])))
    ";
    assert_eq!(
        problems(program),
        [
            "this holds an int | str, not a bool @ price > 1.0",
            "this holds an int | str, not a float @ price",
            "`query` should be a Template[int | str], but this is a str @ f\"select {name}\"",
            "this holds a LiteralStr, not a str @ f\"{name}\"",
        ]
    );
}

/// A method an operator or a builtin calls takes what that passes and gives back what it needs, said
/// where it's declared. Each of these checked, and then a call through it didn't build.
#[test]
fn a_method_an_operator_calls_has_its_shape() {
    let of = |method: &str| {
        let gives = method.contains("->");
        let body = if method.contains("Iterator") {
            "yield 1"
        } else if method.contains("-> bool") {
            "return True"
        } else if method.contains("-> int") {
            "return 1"
        } else if gives {
            "return self"
        } else {
            "pass"
        };
        problems(&format!("struct Pair:\n    a: int\n\n    {method}:\n        {body}\n"))
    };
    let compares = "takes what's on its right and gives back a bool";
    let combines = "takes what's on its right and gives back a value";
    let indexes = "takes what's in the brackets and gives back the item there";
    let sets = "takes `ref self`, what's in the brackets and the new item, and gives back nothing";
    for (method, name, says) in [
        ("def ==(self, other: Pair) -> int", "==", compares),
        ("def ==(self) -> bool", "==", compares),
        ("def ==(ref self, other: Pair) -> bool", "==", compares),
        ("def <(self, other: Pair) -> int", "<", compares),
        ("def <(self, other: Pair) -> bool?", "<", compares),
        ("def -(self) -> Pair", "-", combines),
        ("def +(self, other: Pair, more: Pair) -> Pair", "+", combines),
        ("def +(self, ref other: Pair) -> Pair", "+", combines),
        ("def +(self, other: Pair)", "+", combines),
        ("def in(self) -> bool", "in", "takes an item and gives back a bool"),
        ("def in(self, item: int) -> int", "in", "takes an item and gives back a bool"),
        ("def len(self, at: int) -> int", "len", "takes only `self` and gives back an int"),
        ("def iter(self) -> int", "iter", "takes only `self` and gives back an `Iterator`"),
        ("def [](self) -> int", "[]", indexes),
        ("def [](self, at: int, by: int) -> int", "[]", indexes),
        ("def []=(ref self, at: int)", "[]=", sets),
        ("def []=(self, at: int, value: int)", "[]=", sets),
    ] {
        let found = of(method);
        let said = found.first().map_or("", String::as_str);
        assert!(said.starts_with(&format!("`Pair`'s `def {name}` {says}")), "{method}: {found:?}");
    }
    for method in [
        "def ==(self, other: Pair) -> bool",
        "def <(self, other: int) -> bool",
        "def -(self, by: int) -> Pair",
        "def in(self, item: str) -> bool",
        "def len(self) -> int",
        "def iter(self) -> Iterator[int]",
        "def [](self, at: (int, int)) -> int",
        "def []=(ref self, at: str, value: int)",
    ] {
        assert_eq!(of(method), Vec::<String>::new(), "{method}");
    }
    // An alias of what's needed is that.
    let alias = "type Sure = bool\n\nstruct Pair:\n    a: int\n\n    def ==(self, other: Pair) -> Sure:\n        return True\n";
    assert_eq!(problems(alias), Vec::<String>::new());
}

/// What calls these methods has no place for a `?` or an `except`, so one that said `fails` had its
/// failure lost: `sheet["b"] = 4` that failed went on as if it hadn't. An operator's value, an item
/// read and a generator's items can be followed by one.
#[test]
fn a_method_called_where_nothing_can_handle_a_failure_cant_fail() {
    let of = |method: &str| {
        problems(&format!(
            "error Bad:\n    why: str\n\nstruct Pair:\n    a: int\n\n    {method}:\n        fail Bad(why='no')\n"
        ))
    };
    for (method, name, called) in [
        ("def []=(ref self, at: str, value: int) fails Bad", "[]=", "`held[at] = value`"),
        ("def str(self) -> str fails Bad", "str", "printing one"),
        ("def len(self) -> int fails Bad", "len", "`len(held)`"),
        ("def in(self, item: int) -> bool fails Bad", "in", "`item in held`"),
        ("def ==(self, other: Pair) -> bool fails Bad", "==", "`held == other`"),
        ("def <(self, other: Pair) -> bool fails Bad", "<", "`held < other`"),
    ] {
        let said = format!("`Pair`'s `def {name}` can't fail: {called} has nowhere to handle it");
        assert!(of(method).iter().any(|found| found.starts_with(&said)), "{method}: {:?}", of(method));
    }
    for method in [
        "def [](self, at: str) -> int fails Bad",
        "def +(self, other: Pair) -> Pair fails Bad",
        "def iter(self) -> Iterator[int] fails Bad",
    ] {
        assert!(!of(method).iter().any(|found| found.contains("can't fail")), "{method}: {:?}", of(method));
    }
}

#[test]
fn a_types_own_equality_takes_its_own_type() {
    let text = "struct Pair:\n    a: int\n\n    def ==(self, other: Pair) -> bool:\n        return True\n\ndef main(stdout: Stdout):\n    stdout.print(Pair(a=1) != 2)\n";
    assert!(problems(text).iter().any(|problem| problem.ends_with("@ 2")), "{:?}", problems(text));
}

#[test]
fn annotations_on_fields_are_checked() {
    let text = "struct User:\n    @serialize(name=\"uid\")\n    id: int\n    @skip\n    total: int\n    \
                @serialize(\"uid\")\n    name: str\n    @json\n    age: int\n    @skip\n    cache = \"\"\n";
    assert_eq!(
        problems(text),
        [
            "`@skip` needs `total` to have a default @ @skip",
            "`@serialize` takes the field's saved name @ @serialize(\"uid\")",
            "there's no annotation called `@json` @ @json",
        ]
    );
}

#[test]
fn a_field_can_be_named_by_a_keyword() {
    let text = "struct User:\n    type: str\n    from = 0\n\ndef main(stdout: Stdout):\n    \
                user = User(type=\"admin\", from=2)\n    stdout.print(user.type, user.from)\n";
    let empty: [&str; 0] = [];
    assert_eq!(problems(text), empty);
}

#[test]
fn every_case_field_is_checked_whether_anything_uses_the_case_or_not() {
    let program = "
        enum Unused:
            A(x: Nope)
            B(y: list[Gone])

        enum Holder[T]:
            Full(item: T)
            Odd(other: U)

        error Failed:
            Missing(what: Absent)
    ";
    assert_eq!(
        problems(&crate::dedent(program)),
        [
            "`Nope` isn't a type @ Nope",
            "`Gone` isn't a type @ Gone",
            "`U` isn't a type @ U",
            "`Absent` isn't a type @ Absent",
        ]
    );
}

/// A default that builds its own type, or one whose default builds it back, would need a value
/// made before each one, without end (fennec#2832). One that gives the field that comes back,
/// or leaves it optional and `None`, ends.
#[test]
fn a_default_that_builds_itself_without_end_is_refused() {
    let endless =
        |at: &str| format!("`{at}`'s default builds a value whose defaults build another, without end");
    let itself = problems(&crate::dedent(
        "
        struct Node:
            value = 0
            next = Node()

        def main(stdout: Stdout):
            stdout.print(Node().value)
        ",
    ));
    assert_eq!(itself.len(), 1, "{itself:?}");
    assert!(itself[0].starts_with(&endless("Node.next")), "{itself:?}");
    let each_other = problems(&crate::dedent(
        "
        struct Ping:
            pong = Pong()

        struct Pong:
            ping = Ping()

        def main(stdout: Stdout):
            stdout.print(1)
        ",
    ));
    assert_eq!(each_other.len(), 2, "{each_other:?}");
    let ended = problems(&crate::dedent(
        "
        struct Node:
            value = 0
            next: Node? = None

        struct Pair:
            first = Node(next=None)
            second = Node(value=1, next=None)

        def main(stdout: Stdout):
            stdout.print(Pair().first.value)
        ",
    ));
    assert_eq!(ended, Vec::<String>::new());
}

#[test]
fn a_case_field_default_has_to_fit_its_type() {
    let program = "
        enum Unused:
            A(x: int = \"text\")
            B(y: int = 1)
    ";
    let found = problems(&crate::dedent(program));
    assert_eq!(found.len(), 1, "{found:?}");
    assert!(found.iter().all(|problem| problem.contains("`x`")), "{found:?}");
}

#[test]
fn a_float_compared_as_not_itself_isnt_a_nan_test() {
    let empty: [&str; 0] = [];
    let held = "struct Unit:\n    speed = 1.5\n";
    assert_eq!(
        in_main_after(held, "x = 1.5\nstdout.print(x != x)"),
        ["`x != x` is always False, since NaN equals NaN here @ x != x"]
    );
    assert_eq!(
        in_main_after(held, "unit = Unit()\nstdout.print(unit.speed != unit.speed)"),
        ["`unit.speed != unit.speed` is always False, since NaN equals NaN here @ unit.speed != unit.speed"]
    );
    for body in [
        "x = 1.5\ny = 2.5\nstdout.print(x != y, x.is_nan())",
        "unit = Unit()\nstdout.print(unit.speed.is_nan(), unit.speed != 1.0)",
        // An int can't be NaN, and the lint has what it means to compare one with itself.
        "x = 1\nstdout.print(x != x)",
    ] {
        assert_eq!(in_main_after(held, body), empty, "{body}");
    }
    let found = in_main_after(held, "x = 1\nstdout.print(x.is_nan())");
    assert_eq!(found.len(), 1, "{found:?}");
}

#[test]
fn a_dict_or_set_cant_hold_what_might_be_missing() {
    let dict = "a dict can't hold optional values";
    for body in [
        "mut ages: dict[str, int?] = {}\nstdout.print(ages)",
        "ages = dict[str, int?]()\nstdout.print(ages)",
        "maybe: int? = None\nages = {\"a\": maybe}\nstdout.print(ages)",
        "ages = {\"a\": 1, \"b\": None}\nstdout.print(ages)",
    ] {
        let found = in_main(body);
        assert!(found.iter().any(|one| one.starts_with(dict)), "{body}: {found:?}");
    }
    // Said once, though the dict written doesn't go where it's put either.
    assert_eq!(
        in_main("ages: dict[str, int] = {\"a\": None}\nstdout.print(ages)"),
        ["a dict can't hold optional values @ {\"a\": None}"]
    );
    let found = in_main("names: dict[str?, int] = {}\nstdout.print(names)");
    assert!(found.iter().any(|one| one.starts_with("a dict's keys can't be optional")), "{found:?}");
    let found = in_main("seen: set[int?] = set()\nstdout.print(seen)");
    assert!(found.iter().any(|one| one.starts_with("a set can't hold optional items")), "{found:?}");
    let fields = problems("struct Book:\n    pages: dict[str, int?]\n");
    assert!(fields.iter().any(|one| one.starts_with(dict)), "{fields:?}");
    // What one holds can come from a call, or from what's put in it later: `set(names)` of a
    // `list[str?]` was built, and could crash.
    let before = "def kept[T: Hashable](all: list[T]) -> set[T]:\n    return set(all)\n\ndef placed[T](all: list[T]) -> dict[int, T]:\n    return {at: one for at, one in enumerate(all)}\n";
    let set = "a set can't hold optional items";
    for (body, said) in [
        ("held = set(all)", set),
        ("held = set(one for one in all)", set),
        ("mut held = set()\nfor one in all: held.add(one)", set),
        ("held = [set(all)]", set),
        ("held = placed(all)", dict),
        ("mut held = {}\nheld[1] = all[0]", dict),
        ("mut held = {}\nheld[all[0]] = 1", "a dict's keys can't be optional"),
        ("held = kept(all)", "an int? isn't a `Hashable`: an int? can't be a dict's key or a set's item"),
    ] {
        let found = in_main_after(before, &format!("all = [1, None]\n{body}\nstdout.print(held)"));
        assert_eq!(found.len(), 1, "{body}: {found:?}");
        assert!(found.iter().any(|one| one.starts_with(said)), "{body}: {found:?}");
    }
    // A list of optionals stays, and so does looking up what may be missing.
    let empty: [&str; 0] = [];
    assert_eq!(
        in_main(
            "mut numbers: list[int?] = [1]\nnumbers.append(None)\nages = {\"a\": 1}\nstdout.print(numbers, ages.get(\"b\"))"
        ),
        empty
    );
}

/// A function by name in a list, a generic's field or a `mut` name leaves room for any that takes
/// and gives back the same, and for no other.
#[test]
fn a_function_by_name_leaves_room_for_any_like_it() {
    let declarations = "struct Cell[T]:\n    held: T\n\n\
                        def one() -> int:\n    return 1\n\ndef two() -> int:\n    return 2\n\n\
                        def words(count: int) -> str:\n    return str(count)\n\n";
    let fits = "mut steps = []\nsteps.append(one)\nsteps.append(two)\n\
                mut cell = Cell(held=one)\ncell.held = two\nheld = cell.held\nstdout.print(held())\n\
                mut turn = one\nturn = two\nstdout.print(turn())";
    assert_eq!(in_main_after(declarations, fits), Vec::<String>::new());
    let another = "mut steps = [one]\nsteps.append(words)\n\
                   mut turn = one\nturn = words\nstdout.print(turn())";
    assert_eq!(
        in_main_after(declarations, another),
        [
            "`append`'s argument should be a () -> int, but this is a (int) -> str @ words",
            "`turn` holds a () -> int, so it can't be given a (int) -> str @ turn",
        ]
    );
}

/// `.Case` is of the enum that goes where it's written, as each side of a one-line `if`, a default
/// after `else`, what a function yields, what an arrow gives back and a comprehension's items do.
#[test]
fn a_case_takes_its_enum_from_where_each_of_these_goes() {
    let text = "\
enum Light:
    On
    Off

enum Door:
    Off
    Shut

def side(n: int) -> Light:
    return .On if n == 0 else .Off

def yields() -> Iterator[Light]:
    yield .Off

def main(stdout: Stdout):
    n = 3
    mut lights: list[Light] = [.Off if n == 3 else .On]
    lights[0] = (.On if n == 1 else .Off) if n < 5 else .Off
    first = lights.pop() else .Off
    last: Light? = None
    pick: (int) -> Light = k => .Off
    made: list[Light] = [.Off for k in range(2)]
    keyed: dict[str, Light] = {str(k): .Off for k in range(2)}
    stdout.print(side(n), list(yields()), first, last else .Off, pick(1), made, keyed)
    # Either may still be named on a side.
    both: Light = Light.On if n == 1 else .Off
    stdout.print(both)
";
    assert_eq!(problems(text), Vec::<String>::new());
}

/// A standard library enum this program doesn't import has no part in what a leading dot means:
/// `std.concurrent`'s `Delivery` has a `One`, and so a program's own `.One` was refused, or was
/// found to be its only one once built.
#[test]
fn a_case_isnt_of_an_enum_nothing_imports() {
    let text = "\
enum Kind:
    One
    Two

def main(stdout: Stdout):
    kinds = [.One, Kind.Two]
    stdout.print(kinds)
";
    assert_eq!(problems(text), Vec::<String>::new());
    let imported = format!("from std.concurrent import Delivery\n\n{text}");
    assert_eq!(problems(&imported), ["more than one enum has a case called `One` @ .One"]);
}

/// A number written out takes the size it goes in as on each side of a one-line `if`, yielded, given
/// back by an arrow and made by a comprehension.
#[test]
fn a_number_takes_its_size_from_where_each_of_these_goes() {
    let text = "\
def yields() -> Iterator[u8]:
    yield 7

def main(stdout: Stdout):
    n = 3
    red: u8 = 255 if n == 3 else 0
    speed: f32? = 0.5 if n == 3 else None
    pick: (int) -> u8 = k => 200
    all: list[u8] = [250 for k in range(2)]
    cells: array[int, 2] = [n, 1] if n == 3 else [1, n]
    stdout.print(red, speed, pick(1), all, cells[0], list(yields()))
    big: u8 = 300 if n == 3 else 0
    stdout.print(big)
";
    assert_eq!(problems(text), ["300 doesn't fit in u8 @ 300"]);
}

/// `is` with an enum's case is a common slip: it says to write `==`, or a `match` for a case that
/// holds something, whether or not another enum has a case by that name.
#[test]
fn is_with_a_case_says_what_asks_it() {
    let program = "
        enum Seat:
            Free
            Taken(by: str)

        enum Room:
            Free

        def main(stdout: Stdout):
            seat = Seat.Taken(by='Fox')
            room: Room? = .Free
            stdout.print(seat is .Free, seat is not Seat.Free, room is .Free)
            if seat is .Taken: stdout.print(seat)
            if seat is .Taken('Fox'): stdout.print(seat)
    ";
    let is = |case: &str| format!("`is` asks which type something is, and `{case}` is a case @");
    assert_eq!(
        problems(program),
        [
            format!("{} seat is .Free", is("Free")),
            "`is not` asks which type something is, and `Free` is a case @ seat is not Seat.Free".to_owned(),
            format!("{} room is .Free", is("Free")),
            format!("{} seat is .Taken", is("Taken")),
            format!("{} seat is .Taken(\"Fox\")", is("Taken")),
        ]
    );
    let helps = helps(program);
    assert_eq!(helps.len(), 5);
    assert!(helps[0].ends_with("write `seat == .Free`"), "{helps:?}");
    assert!(helps[1].ends_with("write `seat != Seat.Free`"), "{helps:?}");
    assert!(helps[3].ends_with("ask with `match seat:` and `case .Taken:`"), "{helps:?}");
}

/// Of several errors, the case to write is the one asked with, by its type, since another may have
/// one of that name: `==` was given for a case that holds something, which it can't be written with.
#[test]
fn is_with_one_errors_case_names_the_error() {
    let program = "
        error DiskError:
            Busy
            Lost(path: str)

        error NetError:
            Lost(path: str, code: int)
            Busy

        def load(path: str) -> str fails DiskError | NetError:
            if path == '': fail DiskError.Busy
            fail NetError.Lost(path, 4)

        def main(stdout: Stdout):
            text = load('a') except why:
                stdout.print(why, why is NetError.Lost, why is DiskError.Lost(where), why is NetError.Busy)
                return
            stdout.print(text)
    ";
    assert_eq!(
        helps(program),
        [
            "ask with `match why:` and `case NetError.Lost:`",
            "ask with `match why:` and `case DiskError.Lost(where):`",
            "write `why == NetError.Busy`",
        ]
    );
}

/// The names in `seat is .Taken(by)` go into the `case` to write, and what reads them isn't
/// refused as well.
#[test]
fn a_case_asked_with_is_keeps_its_names() {
    let program = "
        enum Seat:
            Free
            Taken(by: str, row: int)

        def main(stdout: Stdout):
            seat = Seat.Taken('Fox', 3)
            if seat is .Taken(by, row): stdout.print(by, row + 1)
    ";
    assert_eq!(
        problems(program),
        ["`is` asks which type something is, and `Taken` is a case @ seat is .Taken(by, row)"]
    );
    assert_eq!(helps(program), ["ask with `match seat:` and `case .Taken(by, row):`"]);
    // Written with values, it asks what `==` does, of whatever's asked, and keeps the values.
    let program = "
        enum Seat:
            Free
            Taken(by: str, row: int)

        def next_to(seats: list[Seat], row: int) -> bool:
            return seats[0] is .Taken('Fox', 3) or seats[1] is not .Taken('Fox', row)
    ";
    assert_eq!(
        helps(program),
        ["write `seats[0] == .Taken(\"Fox\", 3)`", "write `seats[1] != .Taken(\"Fox\", row)`"]
    );
    // A name inside a pattern in the brackets is one the `case` gives too, below it as well.
    let program = "
        enum Tree:
            Leaf(size: int)
            Row(items: list[Tree])

        def first(tree: Tree) -> int:
            if tree is .Row([.Leaf(size), rest]):
                if rest is .Row([.Leaf(more)]): return size + more
            return 0
    ";
    assert_eq!(
        helps(program),
        ["ask with `match tree:` and `case .Row(...):`", "ask with `match rest:` and `case .Row(...):`"]
    );
}

/// `csv.Problem` is told the types its module has, and an error's name what finds the right one.
#[test]
fn a_type_a_module_doesnt_have_is_told_the_ones_it_has() {
    let help = |ty: &str| helps(&format!("from std import json, time\n\ndef take(given: {ty}):\n    pass\n"));
    assert_eq!(help("time.Moment"), ["`time`'s types are `Clock`, `Duration`, `Instant` and `Time`"]);
    let fails = "from std import json, time\n\ndef take(text: str) -> int fails json.JsonError:\n    return json.loads[int](text)?\n";
    assert_eq!(
        helps(fails),
        [
            "`json` has no type of that name: leave out the `fails`, and `fennec fix` writes the errors the calls inside fail with"
        ]
    );
}

/// What a comprehension's `if` or a `case`'s guard shows of a union was forgotten, though an
/// `if` on its own line kept it.
#[test]
fn a_comprehensions_if_and_a_guard_show_which_type_a_union_holds() {
    let program = "
        struct Walker:
            steps: int

        struct Tower:
            name: str

        def main(stdout: Stdout):
            things: list[Walker | Tower] = [Walker(1), Tower('north')]
            stdout.print([each.steps for each in things if each is Walker])
            stdout.print({each.name: 1 for each in things if each is not Walker})
            stdout.print(sum(each.steps for each in things if each is Walker and each.steps > 0))
            for each in things:
                match len(things):
                    case 2 if each is Tower: stdout.print(each.name)
                    case _: pass
    ";
    assert_eq!(problems(program), Vec::<String>::new());
}

/// `is` between two values was taken, and answered False even for `count is count`: it asks only
/// whether something is None, or which of a union's types it is.
#[test]
fn is_between_two_values_points_at_equals() {
    let program = "
        enum Light:
            On
            Off

        def main(stdout: Stdout):
            count = 1
            light = Light.On
            stdout.print(count is count, count is not 2, 'a' is 'a', light is Light.On)
            seen: int? = count
            stdout.print(seen is None, None is seen, seen is not None, seen is count)
    ";
    let is = "`is` asks whether something is None, or which type it is @";
    assert_eq!(
        problems(program),
        [
            format!("{is} count is count"),
            "`is not` asks whether something is None, or which type it is @ count is not 2".to_owned(),
            format!("{is} \"a\" is \"a\""),
            "`is` asks which type something is, and `On` is a case @ light is Light.On".to_owned(),
            format!("{is} seen is count"),
        ]
    );
    assert_eq!(
        helps("def same(a: int, b: int) -> bool: return a is not b\n"),
        ["compare two values with `!=`"]
    );
}

/// `while queue.pop() is item:` was told only that `item` doesn't exist, once for each place that
/// reads it, and `is (_, item)` that `_` can't be read. Each says what gives a value a name.
#[test]
fn is_with_new_names_says_what_gives_them() {
    let program = "
        struct Pos:
            x: int
            y: int

        def run(ref all: list[(int, Pos)], ref spots: list[Pos], maybe: Pos?):
            while all.pop() is (_, there):
                _ = there.x
            while spots.pop() is spot:
                _ = spot.x
            if all.pop() is (_, first):
                _ = first.x
            if spots.pop() is one:
                _ = one.x
            if spots.pop() is Pos(_, y):
                _ = y
            if maybe is given:
                _ = given.x
            if maybe is mayb:
                pass
    ";
    let named = "`is` asks whether something is None, or which type it is, and gives nothing a name @";
    let asked = ["(_, there)", "spot", "(_, first)", "one", "Pos(_, y)", "given"];
    let mut expected: Vec<String> = asked.iter().map(|written| format!("{named} {written}")).collect();
    expected.push("`mayb` doesn't exist @ mayb".to_owned());
    assert_eq!(problems(program), expected);
    assert_eq!(
        helps(program),
        [
            "write `while True:`, with `_, there = all.pop() else break` as its first line",
            "write `while True:`, with `spot = spots.pop() else break` as its first line",
            "write `found = all.pop()` on a line above, ask `found is not None`, and then `_, first = found`",
            "write `one = spots.pop()` on a line above, and ask `one is not None`",
            "ask with `match spots.pop():` and `case Pos(_, y):`",
            "ask `maybe is not None`, and read `maybe` itself after it",
            "did you mean `maybe`?",
        ]
    );
    let advised = "
        struct Pos:
            x: int
            y: int

        def run(ref all: list[(int, Pos)], ref spots: list[Pos], maybe: Pos?) -> int:
            mut total = 0
            while True:
                _, there = all.pop() else break
                total += there.x
            found = all.pop()
            if found is not None:
                _, first = found
                total += first.x
            one = spots.pop()
            if one is not None:
                total += one.x
            match spots.pop():
                case Pos(_, y): total += y
                case _: pass
            if maybe is not None:
                total += maybe.x
            return total
    ";
    assert_eq!(problems(advised), Vec::<String>::new());
}

/// A call that gives back nothing leaves nothing for a list to hold, an argument to be or `==` to
/// compare: each was taken, and then couldn't be built.
#[test]
fn a_call_giving_nothing_is_no_value() {
    let program = "
        struct Box[T]:
            item: T

        def ping(): pass

        def same[T](item: T) -> T: return item

        def main(stdout: Stdout):
            stdout.print([ping()], (1, ping()), {1: ping()}, [ping() for _ in range(2)])
            stdout.print(ping() == ping(), ping() is None, repr(ping()))
            _ = Box(ping())
            _ = same(ping())
            match ping():
                case _: stdout.print(1)
    ";
    let nothing = "nothing: what it calls gives back nothing @ ping()";
    assert_eq!(
        problems(program),
        [
            format!("this list would hold {nothing}"),
            format!("this tuple would hold {nothing}"),
            format!("this dict would hold {nothing}"),
            format!("this would hold {nothing}"),
            format!("this compares {nothing}"),
            format!("this asks about {nothing}"),
            format!("`repr` of this would show {nothing}"),
            format!("`Box` would hold {nothing}"),
            format!("this argument would be {nothing}"),
            format!("this `match` would look at {nothing}"),
        ]
    );
}

/// A union's members are saved by their names, a kit's without the kit unless two kits have a type
/// of that name: a saved value would load as the wrong one.
#[test]
fn a_unions_members_are_saved_by_names_that_tell_them_apart() {
    let named = |name: &str| fennec_check::Type::Named(name.to_owned());
    let members =
        [named("one·Note"), named("two·Note"), named("two·Tag"), named("Deque'"), fennec_check::Type::Int];
    let labels = fennec_check::Type::member_labels(&members).unwrap();
    assert_eq!(labels, ["one.Note", "two.Note", "Tag", "Deque", "int"]);
}

/// `-speed` of a type with a `+` and a `*` was told to be read from text, as a number is.
#[test]
fn a_type_negated_is_told_to_have_a_method() {
    let help = |line: &str| {
        helps(&format!(
            "struct Speed:\n    x: float\n\ndef f(speed: Speed, xs: list[int]):\n    _ = {line}\n"
        ))
    };
    assert_eq!(
        help("-speed"),
        ["only a number is negated: a type says its own in a method, as `def negated(self) -> Speed:`"]
    );
    assert_eq!(help("-xs"), ["only a number is negated, as `-count`"]);
    assert_eq!(
        help("-'3'"),
        ["only a number is negated, as `-count`: convert it first, as `-int.parse(text)?`"]
    );
}

/// `_ = None` keeps nothing, so its help was to write a type for a name no one wrote, `_'0`.
#[test]
fn nothing_thrown_away_is_told_to_go() {
    let program = "def main():\n    _ = None\n";
    assert_eq!(helps(program), ["take this line out: it throws away a value with nothing in it"]);
}

/// `int("12")`, as Python reads text, is one mistake wherever its value goes: not also something
/// that can fail with nothing to handle it.
#[test]
fn text_given_to_int_is_one_mistake_wherever_it_goes() {
    let never =
        "`int(...)` converts a number, and never fails: text is read with `int.parse(text)`, which can @ ";
    for line in [
        "total = int(text) + 1\n            stdout.print(total)",
        "stdout.print(twice(int(text)), -int(text))",
        "for at in range(int(text)): stdout.print(at)",
        "if int(text) > 3: stdout.print(\"more\")",
        "stdout.print([int(text)], f\"{int(text)}\")",
        "stdout.print(int(text)? + 1)",
        "count = int(text) except why:\n                stdout.print(why)\n                return\n            stdout.print(twice(count))",
    ] {
        let program = format!(
            "
        def twice(count: int) -> int:
            return count * 2

        def main(stdout: Stdout):
            text = \"12\"
            {line}
    "
        );
        let found = problems(&program);
        assert_eq!(found.len(), line.matches("int(text)").count(), "{line}: {found:?}");
        assert!(found.iter().all(|said| *said == format!("{never}text")), "{line}: {found:?}");
    }
}

/// A failing generator's function given where another kind goes says how it fails once, as its type
/// is written.
#[test]
fn a_failing_generators_function_type_says_how_it_fails_once() {
    let program = "
        error Shut:
            pass

        def counted(name: str) -> Iterator[int] fails Shut:
            if name == \"\": fail Shut()
            yield 1

        def used(make: (str) -> Iterator[int]) -> int:
            return len(list(make(\"a\")))

        def main(stdout: Stdout):
            stdout.print(used(counted))
    ";
    assert_eq!(
        problems(program),
        [
            "`make` should be a (str) -> Iterator[int], but this is a (str) -> Iterator[int] fails Shut @ counted"
        ]
    );
}
