//! Calls and construction: arguments matched to parameters and fields, methods and enum
//! cases that exist, and builtins called the right way.

use crate::{helps, in_main, problems};

const TYPES: &str = "
struct Enemy:
    name: str
    health = 100

    def at(name: str):
        Enemy(name=name)

    def zero():
        Enemy(name='zero')

    def heal(self, amount: int):
        self.health + amount

enum Shape:
    Circle(radius: float)
    Rect(width: float, height: float)
    Point

enum Team:
    Point
";

fn with_types(body: &str) -> Vec<String> {
    crate::in_main_after(TYPES, body)
}

#[test]
fn arguments_match_parameters() {
    let program = "
        def area(width: float, height: float):
            width * height

        def main(stdout: Stdout):
            _ = area(1.0, 2.0)
            _ = area(height=1.0, width=2.0)
            _ = area(1.0, 2.0, 3.0)
            _ = area(1.0)
            _ = area(1.0, width=2.0)
            area(1.0, deep=2.0)
    ";
    assert_eq!(
        problems(program),
        [
            "`area` takes 2 arguments @ 3.0",
            "`area` is missing its `height` argument @ area(1.0)",
            "`area` is missing its `height` argument @ area(1.0, width=2.0)",
            "`width` is given twice @ 2.0",
            "`area` has no parameter called `deep` @ 2.0",
        ]
    );
    assert_eq!(helps("def f():\n    1\n\ndef g():\n    f(1)\n"), ["`f` takes no arguments"]);
    assert_eq!(helps("def f(a: int, b: int):\n    a\n\ndef g():\n    f(c=1)\n"), ["`f` takes `a`, `b`"]);
}

#[test]
fn arguments_have_the_parameters_types() {
    let program = "
        def scale(speed: float, items: list[int], name: str?):
            speed

        def main(stdout: Stdout):
            _ = scale(int(1), [1], None)
            _ = scale(1.0, ['a'], 'x')
            _ = scale(1.0, [], 3)
            scale(speed=1.0, items=[1], name=None)
    ";
    assert_eq!(
        problems(program),
        [
            "`speed` should be a float, but this is an int @ int(1)",
            "`items` should be a list[int], but this is a list[str] @ ['a']".replace('\'', "\"").as_str(),
            "`name` should be a str?, but this is an int @ 3",
        ]
    );
    assert_eq!(
        helps("def f(n: int):\n    n\n\ndef g():\n    f(1.5)\n"),
        ["convert it with int(...), round(...) or math.floor(...)"]
    );
    assert_eq!(
        helps("def f(n: str):\n    n\n\ndef g():\n    f(1.5)\n"),
        ["turn it into text with an f-string, as `f\"{count}\"`, or `str(count)`"]
    );
    assert_eq!(
        helps("def f(n: float):\n    n\n\ndef g():\n    f(int(1))\n"),
        ["convert it with `float(...)`: only a whole number written out is a float by itself"]
    );
}

#[test]
fn structs_get_every_field_without_a_default() {
    let program = "
        _ = Enemy(name='Ash')
        _ = Enemy('Ash', 50)
        _ = Enemy(health=5)
        _ = Enemy(name='Ash', hp=5)
        _ = Enemy('Ash', 50, 3)
        _ = Enemy('Ash', name='Kit')
        _ = Enemy(name=5)
    ";
    assert_eq!(
        with_types(program),
        [
            "`Enemy` needs a value for `name` @ Enemy(health=5)",
            "`Enemy` has no field called `hp` @ 5",
            "`Enemy` takes 2 values @ 3",
            "this field is given twice @ 'Kit'".replace('\'', "\"").as_str(),
            "`name` should be a str, but this is an int @ 5",
        ]
    );
    assert_eq!(helps("struct A:\n    n: int\n\ndef f():\n    A()\n"), ["pass it, like `A(n=...)`"]);
    assert_eq!(helps("struct A:\n    n: int\n\ndef f():\n    A(m=1)\n"), ["`A` takes `n`"]);
}

/// A field `copy` changes is given what making the value gives it: a number written out is the
/// field's own size, where `copy(lamp, level=8)` said it was an `int`, and a leading-dot case the
/// field's enum's.
#[test]
fn a_field_copy_changes_takes_what_the_field_does() {
    let declared = "enum Light:\n    On\n    Off\n\nenum Door:\n    On\n    Shut\n\nstruct Lamp:\n    level: u8\n    warmth: f32\n    steps: list[u8]\n    timer: u16?\n    light: Light\n";
    let change = |changed: &str| {
        crate::in_main_after(
            declared,
            &format!(
                "    lamp = Lamp(level=3, warmth=0.5, steps=[1], timer=None, light=.Off)\n    stdout.print(copy(lamp, {changed}))\n"
            ),
        )
    };
    assert_eq!(change("level=8, warmth=1.5, steps=[1, 255], timer=60, light=.On"), [""; 0]);
    assert_eq!(change("level=300"), ["300 doesn't fit in u8 @ 300"]);
    assert_eq!(change("timer=\"soon\""), ["`timer` should be a u16?, but this is a str @ \"soon\""]);
}

#[test]
fn enum_cases_are_built_by_name() {
    let program = "
        shapes = [.Circle(radius=1.0), Shape.Rect(1.0, 2.0), Shape.Point, .Rect(width=1.0)]
        Shape()
        .Triangle
        .Point
        Shape.Hexagon(1)
        _ = .Circle(radius=int(1))
    ";
    assert_eq!(
        with_types(program),
        [
            "`Shape.Rect` needs a value for `height` @ .Rect(width=1.0)",
            "`Shape` is an enum, so pick one of its cases @ Shape()",
            "no enum has a case called `Triangle` @ .Triangle",
            "more than one enum has a case called `Point` @ .Point",
            "`Shape` has nothing called `Hexagon` @ Shape.Hexagon(1)",
            "`radius` should be a float, but this is an int @ int(1)",
        ]
    );
    let help = helps(&format!("{TYPES}\ndef f():\n    Shape()\n    .Point\n"));
    assert_eq!(
        help,
        [
            "write one of `Shape.Circle`, `Shape.Rect`, `Shape.Point`",
            "say which one: `Shape.Point` or `Team.Point`"
        ]
    );
}

/// A case written with no enum is never offered as a case of a std module's own enum, which the
/// program can't name: `fail .Now` in a `main` was offered `.Row`, as `PgMessage.Row`, of
/// `std.postgres`'s inside (fennec#2821). An enum of the program's own still is.
#[test]
fn a_case_no_enum_has_is_never_offered_one_of_std_s_own() {
    let help = helps("def main() -> int:\n    x = .Now\n    return 0\n");
    assert!(help.iter().all(|said| !said.contains("PgMessage")), "{help:?}");
    let help =
        helps("enum Weather:\n    Snow\n    Rain\n\ndef main() -> int:\n    x = .Rian\n    return 0\n");
    assert_eq!(help, ["did you mean `.Rain`, as `Weather.Rain`?"]);
}

/// A case written with no enum is only ever one of the enums the program can name: `.Failed`
/// where an `int` goes was said to be `Outcome.Failed` or `PgMessage.Failed`, of `std.postgres`'s
/// inside, which left what was wrong unsaid.
#[test]
fn a_case_written_with_no_enum_is_never_one_of_std_s_own() {
    let program = "enum Outcome:\n    Failed(reason: str)\n    Done\n\ndef main(stdout: Stdout):\n    \
                   n = int.parse('x') except InvalidValue(): .Failed(reason='bad')\n    stdout.print(n)\n";
    assert_eq!(
        problems(program),
        [
            "the call and this `except` give an int and an Outcome @ int.parse(\"x\") except InvalidValue(): .Failed(reason=\"bad\")\n"
        ]
    );
}

/// Python's `splitlines` is spelled too far from `lines` to be offered as one like it, so it's
/// pointed at it by name.
#[test]
fn python_s_splitlines_is_pointed_at_lines() {
    assert_eq!(helps("def main(stdout: Stdout):\n    stdout.print('a b'.splitlines())\n"), ["use `lines()`"]);
}

#[test]
fn named_constructors_and_methods_exist() {
    let program = "
        a = Enemy.at('Ash')
        b = Enemy.zero
        c = Enemy.zero()
        stdout.print(a.heal(1), b.heal(1), c.name)
        a.explode()
        Enemy.heal(1)
        Enemy.at
        _ = a.heal()
        _ = a.heal(1, 2)
    ";
    assert_eq!(
        with_types(program),
        [
            "`Enemy.zero` is a function: call it, as `Enemy.zero()` @ Enemy.zero",
            "`Enemy` has no method `explode` @ a.explode()",
            "`heal` needs an `Enemy` to call it on @ Enemy.heal(1)",
            "`Enemy` has nothing called `at` @ Enemy.at",
            "`heal` is missing its `amount` argument @ a.heal()",
            "`heal` takes 1 argument @ 2",
        ]
    );
}

/// A function on a type is called with its brackets, even one that takes nothing, so a name
/// written after a type without them is a case or a field. The fix writes the brackets.
#[test]
fn a_function_on_a_type_that_takes_nothing_is_called_with_its_brackets() {
    let source = "struct Vec3:\n    x = 0.0\n\n    def zero() -> Vec3:\n        return Vec3()\n\n\
                  def main(stdout: Stdout):\n    origin = Vec3.zero\n    stdout.print(origin.x, Vec3.zero().x)\n";
    assert_eq!(problems(source), ["`Vec3.zero` is a function: call it, as `Vec3.zero()` @ Vec3.zero"]);
    let module = fennec_syntax::parse(source).unwrap();
    let diagnostics = fennec_check::check(&module).err().unwrap_or_default();
    let fixed = fennec_syntax::apply_fixes(source, 0, &diagnostics).unwrap();
    assert!(fixed.contains("    origin = Vec3.zero()\n"), "{fixed}");
    assert!(problems(&fixed).is_empty(), "{fixed}");
}

#[test]
fn fields_exist_on_structs_and_errors() {
    let program = "
        error Missing:
            path: str

        struct Box:
            size = 1

        def main(stdout: Stdout):
            stdout.print(Box().size, Box().weight, Missing('x').path, Missing('x').file)
            one = 1
            stdout.print(stdout.name, one.real, Box().size.real)
    ";
    assert_eq!(
        problems(program),
        [
            "`Box` has no field `weight` @ Box().weight",
            "`Missing` has no field `file` @ Missing('x').file".replace('\'', "\"").as_str(),
            "`Stdout` has no field `name` @ stdout.name",
            "an int has no field `real` @ one.real",
            "an int has no field `real` @ Box().size.real",
        ]
    );
}

#[test]
fn a_function_in_a_field_is_called_as_a_method_is() {
    let program = "
        error Refused:
            why: str

        struct Button:
            label: str
            on_click: (int) -> str
            on_hover: ((int) -> str)? = None
            check: ((int) -> bool fails Refused)? = None

        struct Holder:
            button: Button?

        def main(stdout: Stdout):
            button = Button(\"ok\", on_click=(at) => f\"at {at + 1}\", on_hover=(at) => \"over\")
            stdout.print(button.on_click(3).upper())
            _ = button.on_click(\"three\")
            _ = button.on_click()
            _ = button.on_hover(1)
            _ = button.label(1)
            if button.on_hover is not None:
                stdout.print(button.on_hover(1))
            if button.check is not None:
                button.check(1)
            holder = Holder(None)
            stdout.print(holder.button.on_click(1) else \"none\")
    ";
    assert_eq!(
        problems(program),
        [
            "argument 1 should be an int, but this is a str @ \"three\"",
            "this function is missing its argument 1 @ button.on_click()",
            "the function in `on_hover` might be None @ button.on_hover(1)",
            "`label` is a field of a Button, and a str can't be called @ button.label(1)",
            "this can fail, but nothing handles it @ button.check(1)",
            "`holder.button` might be None, and an `else` after the call of a field's function doesn't cover that @ holder.button.on_click(1)",
        ]
    );
}

#[test]
fn a_method_cant_take_the_name_of_a_field() {
    let program = "
        struct Tank:
            size: int

            def size(self) -> int:
                return 1

        struct Pipe:
            wide: int

        extend Pipe:
            def wide(self) -> int:
                return 2
    ";
    assert_eq!(
        problems(program),
        [
            "`Tank` has a field called `size`, so no method can be @ def size(self) -> int",
            "`Pipe` has a field called `wide`, so no method can be @ def wide(self) -> int",
        ]
    );
}

#[test]
fn builtin_values_have_their_methods() {
    let program = "
        mut queue = ['a']
        queue.push('b')
        'text'.trim()
        'text'.to_uppercase()
        'text'.toLowerCase()
        stdout.log(1)
        queue.copy()
        queue.size()
        (1, 2).first()
    ";
    assert_eq!(
        in_main(program),
        [
            "a list has no method `push` @ queue.push('b')".replace('\'', "\"").as_str(),
            "a str has no method `trim` @ 'text'.trim()".replace('\'', "\"").as_str(),
            "a str has no method `to_uppercase` @ 'text'.to_uppercase()".replace('\'', "\"").as_str(),
            "a str has no method `toLowerCase` @ 'text'.toLowerCase()".replace('\'', "\"").as_str(),
            "`Stdout` has no method `log` @ stdout.log(1)",
            "a list has no method `copy` @ queue.copy()",
            "a list has no method `size` @ queue.size()",
            "a tuple has no method `first` @ (1, 2).first()",
        ]
    );
    let hints = helps(
        "def main(stdout: Stdout):\n    mut q = [1]\n    q.push(1)\n    'a'.trim()\n    'a'.to_uppercase()\n    'a'.toLowerCase()\n    stdout.log(1)\n    q.copy()\n    q.size()\n    q.first()\n    q.zap()\n",
    );
    assert_eq!(
        hints,
        [
            "use `append`",
            "use `strip()`",
            "use `upper()`",
            "use `lower()`",
            "use `stdout.print(...)`",
            "a plain `=` makes a copy already: `kept = value`",
            "use `len(x)`",
            "write `items[0]`",
            "`list[int]`'s methods are `append`, `capacity`, `clear`, `count`, `discard`, `extend`, `get`, `index`, `insert`, `pop`, `remove`, `remove_where`, `reserve`, `reverse`, `sort` and `swap`",
        ]
    );
}

/// A dict takes a key out with `pop(key)` alone, so its `remove` is refused and points there,
/// where a list's and a set's `remove(item)` are still theirs.
#[test]
fn a_dicts_remove_points_at_pop() {
    let program = "def main(stdout: Stdout):\n    mut ages = {\"ana\": 31}\n    _ = ages.remove(\"ana\")\n    mut names = [\"ana\"]\n    _ = names.remove(\"ana\")\n    stdout.print(ages, names)\n";
    assert_eq!(problems(program), ["a dict has no method `remove` @ ages.remove(\"ana\")"]);
    assert_eq!(
        helps(program),
        ["a dict takes a key out with `pop(key)`, which gives `None` when it isn't there"]
    );
}

/// A call given too many or too few arguments says how many its function takes and how it's
/// written, at the first argument too many: an `upper(".,")` meets an `upper()` that takes none.
#[test]
fn a_call_given_the_wrong_number_of_arguments_shows_how_its_written() {
    let program =
        "def main(stdout: Stdout):\n    stdout.print(\" a.b \".upper(\".,\"), \"a b\".replace(\"a\"))\n";
    assert_eq!(
        problems(program),
        [
            "`upper` takes no arguments, but this gives it 1 @ \".,\"",
            "`replace` takes 2 arguments, but this gives it 1 @ \"a b\".replace(\"a\")",
        ]
    );
    assert_eq!(helps(program), ["it's written `str.upper()`", "it's written `str.replace(str, str)`"]);
}

/// A method a built-in type doesn't have names the one spelled most like it, or what to write
/// instead: `stderr.print` is told of `Stderr`'s `write_line`, and how it's called (the first-hour
/// trial).
#[test]
fn a_missing_method_names_what_the_type_has() {
    let program = "def main(stdout: Stdout, stderr: Stderr):\n    stderr.print(\"hi\")\n    stdout.print(\"abc\".uper())\n";
    assert_eq!(
        helps(program),
        [
            "`Stderr` writes a line with `write_line`, which can fail: `stderr.write_line(...)?`, from a function that says `fails IoError`",
            "did you mean `upper`?",
        ]
    );
}

#[test]
fn builtin_methods_take_the_right_arguments() {
    let program = "
        mut items = [3, 1]
        items.sort(key=n => -n)
        items.append(1, 2)
        items.insert(1)
        _ = items.pop(key=1)
        _ = items.count(by=1)
        _ = 'a b'.split(' ', 1)
        stdout.print(1, 2, 3)
    ";
    assert_eq!(
        in_main(program),
        [
            "`append` takes 1 argument, but this gives it 2 @ 2",
            "`insert` takes 2 arguments, but this gives it 1 @ items.insert(1)",
            "`pop` doesn't take `key` @ items.pop(key=1)",
            "`count` has no parameter called `by` @ 1",
            "`split` takes at most 1 argument, but this gives it 2 @ 1",
        ]
    );
}

#[test]
fn builtins_take_the_right_arguments() {
    let program = "
        _ = [1].len(2)
        _ = sorted([1], key=n => n, reverse=1)
        _ = sum([1], key=n => n)
        _ = range(1, 2, 3, 4)
        _ = range('a')
        len(5)
        zip([1])
        _ = set()
        _ = round(1.5, 2)
        _ = any([1])
    ";
    assert_eq!(
        in_main(program),
        [
            "`len` takes no arguments, but this gives it 1 @ 2",
            "`reverse` should be a bool, but this is an int @ 1",
            "`sum` doesn't take `key` @ sum([1], key=n => n)",
            "`range` takes 1 to 3 arguments, but this gives it 4 @ 4",
            "`range`'s argument should be an int, but this is a str @ \"a\"",
            "an int has no method `len` @ len(5)",
            "`zip` takes 2 arguments, but this gives it 1 @ zip([1])",
            "`any` needs bools, but got an int @ any([1])",
        ]
    );
}

/// Python's `enumerate(items, start=1)` is told to count from 1 with `at + 1`, and Python's and
/// Rust's names for `str`'s letter checks are told Fennec's (the first-hour newcomer pass).
#[test]
fn pythons_and_rusts_spellings_are_told_fennecs() {
    let program = "def main(stdout: Stdout):\n    for at, word in enumerate(['a'], start=1):\n        stdout.print(at, word)\n    word = 'Ab1'\n    stdout.print(word.is_alphanumeric(), word.is_alpha(), word.is_whitespace(), word.is_uppercase(), word.is_lowercase(), word.isnumeric())\n";
    assert_eq!(
        helps(program),
        [
            "take `start=` off: `enumerate` counts from 0, so write `at + 1` where you'd count from 1",
            "use `isalnum()`",
            "use `isalpha()`",
            "use `isspace()`",
            "use `isupper()`",
            "use `islower()`",
            "use `isdigit()`, which takes the digits 0 to 9",
        ]
    );
}

/// `copy` with fields changes fields that exist, to values of their types. `replace` was its old
/// name, which `fennec fix` moves to `copy`.
#[test]
fn copy_with_fields_changes_fields_that_exist() {
    let program = "
        enemy = Enemy(name='Ash')
        _ = copy(enemy, health=5)
        _ = copy(enemy, hp=5)
        _ = copy(enemy, health='x')
        _ = replace(enemy, health=6)
    ";
    assert_eq!(
        with_types(program),
        [
            "`Enemy` has no field called `hp` @ 5",
            "`health` should be an int, but this is a str @ 'x'".replace('\'', "\"").as_str(),
            "`replace` is called `copy` now: `copy(value, field=new)` @ replace",
        ]
    );
}

#[test]
fn builtin_types_are_built_the_right_way() {
    let program = "
        a = Table[Enemy]()
        b = SoaList[Enemy]()
        c = Path('/tmp')
        d = Table(1)
        e = Path(1)
        f = Id()
    ";
    let imports =
        "from std.collections import Id, Table\nfrom std.layout import SoaList\nfrom std.path import Path";
    assert_eq!(
        crate::in_main_after(&format!("{imports}\n{TYPES}"), program),
        [
            "`Table` is made with its item's type and nothing else @ Table(1)",
            "`text` should be a str, but this is an int @ 1",
            "`Id` isn't made by calling it @ Id()",
        ]
    );
}

/// An arrow given for a field takes its parameters' types from the field's function type.
#[test]
fn an_arrow_takes_its_types_from_the_field_it_fills() {
    let program = "
        struct Step:
            change: (int, str) -> int

        struct Holder[T]:
            value: T

        def main(stdout: Stdout):
            step = Step(change=(n, text) => n + len(text))
            change = step.change
            held: Holder[(int) -> int] = Holder(value=n => n + 1)
            value = held.value
            stdout.print(change(3, \"ab\"), value(3))
            wrong = Step(change=(n, text) => n + text)
            kept = wrong.change
            stdout.print(kept(1, \"a\"))
    ";
    assert_eq!(problems(program), ["can't use `+` on an int and a str @ n + text"]);
}

#[test]
fn values_held_in_names_can_be_called() {
    let program = "
        def double(n: int):
            n * 2

        def main(stdout: Stdout):
            twice = double
            stdout.print(twice(1), twice(1, 2))
            add = (a, b) => a + b
            stdout.print(add(1, 2, 3))
    ";
    assert_eq!(
        problems(program),
        [
            "`double` takes 1 argument @ 2",
            "can't tell the type of `a` @ (a, b) => a + b",
            "can't tell the type of `b` @ (a, b) => a + b",
            "`this function` takes 2 arguments @ 3",
        ]
    );
}

#[test]
fn a_named_function_goes_where_its_function_type_is_written() {
    let program = "
        def twice(n: int) -> int:
            return n * 2

        def add(a: int, b: int) -> int:
            return a + b

        def bump(ref n: int):
            n += 1

        def apply(f: (int) -> int, n: int) -> int:
            return f(n)

        def main(stdout: Stdout):
            step: (int) -> int = twice
            bumped: (int) -> int = n => n + 1
            stdout.print(apply(twice, 3), step(1), bumped(1))
            stdout.print(apply(add, 1))
            touch: (int) -> nothing = bump
    ";
    assert_eq!(
        problems(program),
        [
            "`f` should be a (int) -> int, but this is a (int, int) -> int @ add",
            "`bump` takes `ref n`, so it can't be held as a value @ bump",
        ]
    );
}

/// What a call that gives back nothing gives, `?` after one that fails included, isn't printed or
/// kept in a name, and a function with type parameters or a `ref` parameter isn't held as a
/// value: native code has nothing to hold for either. Each is said once, where it's kept, and
/// called on a line of its own, or by its name, each is fine, as is `_ =`.
#[test]
fn what_has_no_value_to_hold_isnt_kept_or_shown() {
    let program = "
        error Oops:
            Bad

        def greet(stdout: Stdout):
            stdout.print('hi')

        def risky(flag: bool) fails Oops:
            if flag:
                fail .Bad

        def same[T](value: T) -> T:
            return value

        def bump(ref total: int):
            total += 1

        def doubled(number: int) -> int:
            return number * 2

        def main(stdout: Stdout) fails Oops:
            stdout.print(greet(stdout))
            kept = greet(stdout)
            stdout.print(kept)
            stdout.print(risky(False)?)
            done = risky(False)?
            step = same
            pushed = bump
            greet(stdout)
            risky(False)?
            _ = greet(stdout)
            mut total = same(1)
            bump(ref total)
            twice = doubled
            stdout.print(f'{twice(total)}')
            _ = (step, pushed, done)
    ";
    assert_eq!(
        problems(program),
        [
            "printing this would show nothing: what it calls gives back nothing @ greet(stdout)",
            "`kept` would hold nothing: what it calls gives back nothing @ greet(stdout)",
            "printing this would show nothing: what it calls gives back nothing @ risky(False)?",
            "`done` would hold nothing: what it calls gives back nothing @ risky(False)?",
            "`same` has type parameters, so it can't be held as a value @ same",
            "`bump` takes `ref total`, so it can't be held as a value @ bump",
        ]
    );
}

/// One that can't be held is refused wherever it would be, not only where it's given a name: in a
/// list, a struct, either side of an `if`, or passed to a function that takes any type. Called by
/// its name, it's fine.
#[test]
fn a_function_that_cant_be_held_goes_nowhere_as_a_value() {
    let program = "
        struct Box[T]:
            value: T

        def bump(ref at: int) -> int:
            at += 1
            return at

        def same[T](value: T) -> T:
            return value

        def lent(n: int) -> with int:
            lend n

        def doubled(n: int) -> int:
            return n * 2

        def main(stdout: Stdout):
            mut at = 1
            def nested(ref to: int):
                to += 1
            nested(ref at)
            with lent(same(bump(ref at))) as held:
                stdout.print(held, same(doubled)(1), [doubled][0](2), Box(doubled).value(3))
            {line}
    ";
    let empty: [&str; 0] = [];
    assert_eq!(problems(&program.replace("{line}", "pass")), empty);
    let bump = "`bump` takes `ref at`, so it can't be held as a value @ bump";
    let generic = "`same` has type parameters, so it can't be held as a value @ same";
    let source = "`lent` is a `with` source, so it can't be held as a value @ lent";
    for (line, said) in [
        ("stdout.print([bump][0](ref at))", vec![bump]),
        ("stdout.print(same(bump)(ref at))", vec![bump]),
        ("stdout.print((bump if at == 1 else bump)(ref at))", vec![bump, bump]),
        ("stdout.print([step(ref at) for step in [bump]])", vec![bump]),
        ("same(nested)(ref at)", vec!["`nested` takes `ref to`, so it can't be held as a value @ nested"]),
        ("stdout.print([same][0](1))", vec![generic]),
        ("stdout.print(len({'a': same}))", vec![generic]),
        ("kept: list[(int) -> int] = [same]", vec![generic]),
        ("kept = lent", vec![source]),
        ("with same(lent)(1) as held: stdout.print(held)", vec![source]),
        ("with [lent][0](1) as held: stdout.print(held)", vec![source]),
    ] {
        assert_eq!(problems(&program.replace("{line}", line)), said, "{line}");
    }
}

/// What gives nothing isn't kept through an `if` or a `match` either, and has no `None` for an
/// `else` to stand in for.
#[test]
fn nothing_isnt_kept_through_what_picks_it() {
    let program = "
        error Bad:
            why: str

        def shown(stdout: Stdout) fails Bad:
            stdout.print('shown')

        def main(stdout: Stdout):
            at = 1
            stdout.print(1) if at == 1 else stdout.print(2)
            _ = stdout.print(1) if at == 1 else stdout.print(2)
            picked = (stdout.print(1) if at == 1 else stdout.print(2))
            matched = match at:
                case 1: stdout.print(1)
                case _: stdout.print(2)
            handled = shown(stdout) except why: stdout.print(why)
            stdout.print(3) else stdout.print(4)
    ";
    let said = problems(program);
    let said: Vec<&str> = said.iter().filter_map(|said| said.split(" @ ").next()).collect();
    assert_eq!(
        said,
        [
            "`picked` would hold nothing: what it calls gives back nothing",
            "`matched` would hold nothing: what it calls gives back nothing",
            "`handled` would hold nothing: what it calls gives back nothing",
            "this gives nothing back, so it has no `else`",
        ]
    );
}

#[test]
fn result_expect_needs_a_reason() {
    let program = "
        error Oops:
            why: str

        def risky(n: int):
            if n > 1:
                fail Oops('big')
            n

        def main(stdout: Stdout):
            stdout.print(risky(1).expect('it is small') + 1)
            _ = risky(1).expect()
            _ = risky(1).expect('')
            _ = risky(1).expect('   ')
            risky(1).expect(5)
    ";
    assert_eq!(
        problems(program),
        [
            "`expect` needs a reason this can't fail @ risky(1).expect()",
            "say why this can't fail @ \"\"",
            "say why this can't fail @ \"   \"",
            "`expect` needs a reason this can't fail @ risky(1).expect(5)",
        ]
    );
}

#[test]
fn collections_and_tuples_match_their_types_item_by_item() {
    let program = "
        def f(table: dict[str, int], pair: (int, str), maybe: str?):
            pass

        def main(stdout: Stdout):
            f({'a': 1}, (1, 'a'), 'x')
            f({}, (1, 'b'), None)
            f({1: 1}, (1, 2), [1].index(1))
            f({'a': 'b'}, (1,), None)
    ";
    assert_eq!(
        problems(program),
        [
            "`table` should be a dict[str, int], but this is a dict[int, int] @ {1: 1}",
            "`pair` should be a (int, str), but this is a (int, int) @ (1, 2)",
            "`maybe` should be a str?, but this is an int? @ [1].index(1)",
            "`table` should be a dict[str, int], but this is a dict[str, str] @ {\"a\": \"b\"}",
            "`pair` should be a (int, str), but this is a (int,) @ (1,)",
        ]
    );
}

#[test]
fn types_and_builtins_are_not_values() {
    let program = "
        struct Enemy:
            health = 100

        enum Shape:
            Point

        def main(stdout: Stdout):
            measure = sum
            kind = Enemy
            stdout.print(mystery.field, Shape.Hexagon)
    ";
    assert_eq!(
        problems(program),
        [
            "`sum` can only be called @ sum",
            "`Enemy` is a type, not a value @ Enemy",
            "`mystery` doesn't exist @ mystery",
            "`Shape` has nothing called `Hexagon` @ Shape.Hexagon",
        ]
    );
}

const MONEY: &str = "
struct Money:
    cents: int

    def +(self, other: Money) -> Money:
        return Money(cents=self.cents + other.cents)

struct Flag:
    on: bool

struct Worth:
    cents: int

    def +(self, other: Worth) -> float:
        return 1.5

struct Tip:
    cents: int

    def +(self, other: int) -> Tip:
        return self
";

fn sum_problems(call: &str) -> Vec<String> {
    problems(&format!(
        "{MONEY}\ndef main(stdout: Stdout):\n    wallet = [Money(cents=1)]\n    stdout.print({call})\n"
    ))
}

#[test]
fn sum_needs_nothing_for_numbers_and_a_start_for_the_rest() {
    for fine in [
        "sum([1, 2])",
        "sum([1.5])",
        "sum([1], start=10)",
        "sum([1.5], start=0.5)",
        "sum(wallet, start=Money(cents=0))",
        "sum(m for m in wallet, start=Money(cents=0))",
        "sum([], start=0.0)",
        "sum(['a'], start='')",
        "sum([[1]], start=[])",
        "sum([], start=Money(cents=0))",
    ] {
        assert_eq!(sum_problems(fine), Vec::<String>::new(), "{fine}");
    }
    assert_eq!(
        sum_problems("sum(wallet)"),
        ["`sum` of `Money` needs a starting value: sum(wallet, start=Money(cents=0)) @ sum(wallet)"]
    );
    assert_eq!(
        sum_problems("sum(m for m in wallet)"),
        ["`sum` of `Money` needs a starting value: sum(..., start=Money(cents=0)) @ sum(m for m in wallet)"]
    );
    assert_eq!(
        sum_problems("sum([[1]])"),
        ["`sum` of `list[int]` needs a starting value: sum(..., start=[]) @ sum([[1]])"]
    );
}

/// A number written out as the start of a sum of sized numbers takes their size, negated or not,
/// and has to fit in it. Any other start is held to their type as it is.
#[test]
fn a_written_start_takes_the_size_of_the_items() {
    let program = "small: list[i8] = [1]\nstdout.print(sum(small, start=-1), sum(small, start=1))";
    assert_eq!(in_main(program), Vec::<String>::new());
    let program = "
        levels: list[u8] = [1]
        small: list[i8] = [1]
        speeds: list[f32] = [1.5]
        count = 2
        stdout.print(sum(levels, start=300), sum(small, start=-300), sum(speeds, start=1e40), sum(levels, start=count))
    ";
    assert_eq!(
        in_main(program),
        [
            "300 doesn't fit in u8 @ 300",
            "-300 doesn't fit in i8 @ -300",
            "10000000000000000000000000000000000000000 is too big for an f32 @ 1e40",
            "`sum`'s start should be a u8, but this is an int @ count",
        ]
    );
}

#[test]
fn sum_finds_out_late_that_its_items_need_a_start() {
    let program = format!(
        "{MONEY}
def main(stdout: Stdout):
    mut wallet = []
    stdout.print(sum(wallet))
    wallet.append(Money(cents=1))
"
    );
    assert_eq!(
        problems(&program),
        ["`sum` of `Money` needs a starting value: sum(wallet, start=Money(cents=0)) @ sum(wallet)"]
    );
}

#[test]
fn sum_needs_a_plus_that_adds_two_items() {
    assert_eq!(
        sum_problems("sum([Flag(on=True)], start=Flag(on=False))"),
        ["`sum` adds with `+`, but `Flag` has no `def +` @ sum([Flag(on=True)], start=Flag(on=False))"]
    );
    assert_eq!(
        sum_problems("sum([Flag(on=True)])"),
        ["`sum` adds with `+`, but `Flag` has no `def +` @ sum([Flag(on=True)])"]
    );
    // An item that might be None is told once, not again for what's done with the sum.
    assert_eq!(
        sum_problems("-sum([1, None])"),
        ["`sum` adds its items with `+`, but an item might be None @ sum([1, None])"]
    );
    assert_eq!(sum_problems("sum([True])"), ["`sum` adds with `+`, but `bool` has no `+` @ sum([True])"]);
    assert_eq!(
        sum_problems("sum([Worth(cents=1)], start=Worth(cents=0))"),
        [
            "`sum` needs `+` to give back `Worth`, but `Worth`'s gives a float @ sum([Worth(cents=1)], start=Worth(cents=0))"
        ]
    );
    assert_eq!(
        sum_problems("sum([Tip(cents=1)], start=Tip(cents=0))"),
        [
            "the right side of `+` should be an int, but this is a Tip @ sum([Tip(cents=1)], start=Tip(cents=0))"
        ]
    );
}

#[test]
fn sums_start_has_to_be_an_item() {
    assert_eq!(
        sum_problems("sum(wallet, start=0)"),
        ["`sum`'s start should be a Money, but this is an int @ 0"]
    );
    assert_eq!(
        sum_problems("sum([1.5], start=int(0))"),
        ["`sum`'s start should be a float, but this is an int @ int(0)"]
    );
    assert_eq!(sum_problems("sum([1], 2, 3)"), ["`sum` takes 1 to 2 arguments, but this gives it 3 @ 3"]);
}

#[test]
fn sum_of_a_type_parameter_needs_a_start_and_a_bound_with_plus() {
    let program = "
        interface Addable:
            def +(self, other: Self) -> Self

        interface Named:
            def name(self) -> str

        def total[T: Addable](items: list[T], start: T) -> T:
            return sum(items, start=start)

        def bare[T: Addable](items: list[T]) -> T:
            return sum(items)

        def named[T: Named](items: list[T], start: T) -> T:
            return sum(items, start=start)
    ";
    assert_eq!(
        problems(program),
        [
            "`sum` of `T` needs a starting value: sum(items, start=...) @ sum(items)",
            "`sum` adds with `+`, but `T` has no `def +` @ sum(items, start=start)",
        ]
    );
}

#[test]
fn sum_hints_a_start_from_the_required_fields() {
    let program = "
        struct Bag:
            name: str
            weight: float
            flag: bool
            label = \"bag\"

            def +(self, other: Bag) -> Bag:
                self

        def main(stdout: Stdout):
            stdout.print(sum([Bag(name='a', weight=1.0, flag=True)]))
    ";
    let [problem] = problems(&program.replace('\'', "\"")).try_into().unwrap();
    assert!(
        problem.starts_with(
            "`sum` of `Bag` needs a starting value: sum(..., start=Bag(name=\"\", weight=0.0, flag=...)) @"
        ),
        "{problem}"
    );
}

#[test]
fn sums_error_says_what_to_add() {
    let program = format!(
        "{MONEY}\ndef main(stdout: Stdout):\n    stdout.print(sum([Flag(on=True)], start=Flag(on=False)))\n"
    );
    assert_eq!(helps(&program), ["add `def +(self, other: Flag) -> Flag` to `Flag`"]);
}

#[test]
fn only_sum_takes_a_start() {
    let text = "def main(stdout: Stdout):\n    stdout.print(max([1], start=1))\n";
    assert_eq!(problems(text), ["`max` has no parameter called `start` @ 1"]);
}

#[test]
fn a_literal_default_gives_its_type() {
    let text = "enum Mode:\n    Fast\n    Slow\n\ndef scan(limit=8, ratio=-0.5, name='x', on=True, mode=Mode.Fast) -> str:\n    return f'{limit + 1} {ratio * 2.0} {name.upper()} {not on} {mode}'\n\ndef main(stdout: Stdout):\n    \
        stdout.print(scan(limit=2, mode=.Slow))\n";
    let empty: [&str; 0] = [];
    assert_eq!(problems(text), empty);
    let wrong = text.replace("scan(limit=2", "scan(limit='two'");
    assert!(problems(&wrong).iter().any(|problem| problem.contains("`limit`")), "{:?}", problems(&wrong));
}

#[test]
fn writing_the_type_a_literal_default_gives_is_an_error() {
    let text =
        "def scan(limit: int = 8, label: str? = None, items = list[int]()) -> int:\n    return limit\n";
    assert_eq!(problems(text), ["`limit` takes its type from its default, so `: int` isn't needed @ int"]);
}

/// The advice for an empty `[]` or `{}` can be followed: another name for a type isn't called, and
/// neither is an optional or a union.
#[test]
fn an_empty_default_is_told_a_type_that_can_be_called() {
    let given = [
        ("list[str]", "[]", "`held = list[str]()`, which says its type"),
        ("dict[str, int]", "{}", "`held = dict[str, int]()`, which says its type"),
        ("set[int]", "{}", "`held = set[int]()`, which says its type"),
        ("Names", "[]", "`held = list[str]()`, which says its type"),
        ("list[str]?", "[]", "`held: list[str]? = list[str]()`"),
        ("Names?", "[]", "`held: Names? = list[str]()`"),
        ("Maybe", "[]", "`held: Maybe = list[str]()`"),
        ("list[str] | int", "[]", "`held: list[str] | int = list[str]()`"),
    ];
    let types = "type Names = list[str]\ntype Maybe = list[str]?\n\n";
    for (ty, empty, advice) in given {
        let text = format!("{types}struct Holder:\n    held: {ty} = {empty}\n");
        assert_eq!(helps(&text).last(), Some(&format!("write {advice}")), "{ty}");
        let written = advice.split('`').nth(1).unwrap();
        let followed = format!("{types}struct Holder:\n    {written}\n");
        assert_eq!(problems(&followed), Vec::<String>::new(), "{ty}");
    }
}

#[test]
fn a_default_that_isnt_a_literal_needs_its_type() {
    let text = "def scan(items=[], nothing=None) -> int:\n    return 1\n";
    assert_eq!(
        problems(text),
        [
            "can't tell the type of `items` from its default @ []",
            "can't tell the type of `nothing` from its default @ None",
        ]
    );
}

/// An argument without a name goes before those with one, in every kind of call. `Three(c=3, 5)`
/// put the 5 in `b`, since it's written second, where a function's went in the first parameter.
#[test]
fn an_argument_without_a_name_goes_before_those_with_one() {
    let program = "
        struct Three:
            a: int
            b = 0
            c = 0

            def moved(self, by: int, twice = 0) -> int: return self.a + by + twice

        enum Shape:
            Box(wide: int, name: str)
            Dot

        def total(first: int, last: int) -> int: return first + last

        def main(stdout: Stdout):
            three = Three(c=3, 5)
            shape: Shape = .Box(name=\"x\", 1)
            stdout.print(shape, total(last=1, 2), three.moved(twice=1, 4))
            stdout.print(sorted(key=total, [1]), total(1, last=2), Three(1, 2, c=3))
            stdout.print(copy(b=9, three), total(last=total(last=3, 4), 5, 6))
    ";
    let goes =
        |name: &str, value: &str| format!("this argument has no name, so it goes before `{name}=` @ {value}");
    assert_eq!(
        problems(program),
        [
            goes("c", "5"),
            goes("name", "1"),
            goes("last", "2"),
            goes("twice", "4"),
            goes("key", "[1]"),
            goes("b", "three"),
            goes("last", "5"),
            goes("last", "4"),
        ]
    );
}

/// `items.index_where(each => each.name == name)`, a method no list has, had a second error about
/// `each`, whose type nothing could say.
#[test]
fn an_arrow_given_to_what_isnt_there_is_let_be() {
    let program = "
        struct Thing:
            name: str

        def f(things: list[Thing]):
            _ = things.index_where(each => each.name == 'a')
            _ = missing(each => each.name, 3)
    ";
    assert_eq!(
        problems(program),
        [
            "a list has no method `index_where` @ things.index_where(each => each.name == \"a\")",
            "`missing` doesn't exist @ missing"
        ]
    );
}

/// What Python's own functions and methods take besides, or do, that Fennec's don't.
#[test]
fn what_python_writes_is_told_what_fennec_does() {
    let help = |value: &str| {
        helps(&format!(
            "def f(line: str, ref ages: dict[str, int], names: list[str], maybe: str?):\n    _ = {value}\n"
        ))
    };
    let first = "for the first one only, write `at = line.find(\":\") else len(line)`, then `line[:at]` and `line[at + 1:]`";
    for (value, wanted) in [
        ("line.split(':', 1)", first),
        ("line.partition(':')", first),
        ("line.replace('a', 'b', 1)", "take the number off: `replace` changes every one"),
        ("line.find('a', 2)", "look in what's left, as `line[at:].find(\":\")`, which counts from `at`"),
        ("line.index('a')", "use `find`, which gives `None` when it isn't there"),
        ("line.encode('utf-8')", "take it off: text is always written as UTF-8"),
        (
            "ages.pop('ann', 0)",
            "write what to use when it isn't there after `else`, as `ages.pop(name) else 0`",
        ),
        (
            "max(names, default='')",
            "see that there's something to look at first, as `max(items) if len(items) > 0 else 0`",
        ),
        ("iter(names)", "take it off: a `for` loops over a value as it is"),
        ("names.length", "write `len(x)`"),
        ("line or 'none'", "for what to use when it's empty, write `line if len(line) > 0 else \"none\"`"),
        ("maybe or 'none'", "for what to use when it's None, write `maybe else \"none\"`"),
    ] {
        assert_eq!(help(value), [wanted], "{value}");
    }
}

/// `a + risky()` was told of twice, each time at the whole sum.
#[test]
fn a_failure_in_a_sum_is_told_once_where_it_is() {
    let program = "error Bad:\n    pass\n\ndef risky() -> str fails Bad: fail Bad()\n\ndef f() -> str:\n    return 'a' + risky()\n";
    assert_eq!(problems(program), ["this is the result of something that can fail @ risky()"]);
}

/// `bytes` of a list of `u8` was refused with nothing said, and text joined from a call that can
/// fail was told of twice.
#[test]
fn bytes_and_join_say_what_to_write() {
    let help = |line: &str| helps(&format!("def f(small: list[u8]):\n    _ = {line}\n"));
    assert_eq!(help("bytes(small)"), ["make each an int, as `[int(each) for each in items]`"]);
    let joined = problems("def f():\n    _ = ''.join(str.from_code(n) for n in [65, 66])\n");
    assert_eq!(joined.len(), 1, "{joined:?}");
}

/// One collection where another goes, as `cli.parse(args)`, was refused with nothing said of how
/// to make it.
#[test]
fn one_collection_where_another_goes_says_how_to_make_it() {
    let help = |ty: &str, value: &str| {
        helps(&format!(
            "from std.collections import Deque\n\ndef f(args: Args, names: list[str], ages: dict[str, int], pairs: list[(str, int)], line: str, waiting: Deque[str]):\n    made: {ty} = {value}\n    _ = made\n"
        ))
    };
    let list = "make a list of what it holds, as `list(names)`";
    for (ty, value, wanted) in [
        ("list[str]", "args", list),
        ("list[str]", "set(names)", list),
        ("list[str]", "waiting", list),
        ("list[str]", "('a', 'b')", list),
        ("list[str]", "ages", "take its keys, as `list(ages)`, or its values, as `list(ages.values())`"),
        ("list[str]", "line", "split it, as `line.split(\",\")`, or take its characters, as `list(line)`"),
        ("str", "names", "join them, as `\", \".join(names)`"),
        ("set[str]", "names", "make a set of what it holds, as `set(names)`"),
        ("dict[str, int]", "pairs", "make a dict of the pairs, as `{name: age for name, age in pairs}`"),
    ] {
        assert_eq!(help(ty, value), [wanted], "{ty} = {value}");
    }
    assert_eq!(help("list[int]", "names"), [""]);
}

/// A call with one argument too many, near its start, is told how many it takes, and not that each
/// after it has the next one's type.
#[test]
fn one_argument_too_many_is_told_once_wherever_it_is() {
    let program = |line: &str| {
        format!(
            "struct Stats:\n    health: int\n\ndef hurt(ref stats: Stats, damage: int):\n    \
             stats.health -= damage\n\ndef main():\n    mut one = Stats(health=3)\n    {line}\n"
        )
    };
    let count = "`hurt` takes 2 arguments, but this gives it 3 @ hurt";
    assert_eq!(problems(&program("hurt(9, ref one, 1)")), [format!("{count}(9, ref one, 1)")]);
    assert_eq!(problems(&program("hurt(ref one, \"a\", 1)")), [format!("{count}(ref one, \"a\", 1)")]);
    // Where the first ones fit, it's the last.
    assert_eq!(problems(&program("hurt(ref one, 1, 9)")), ["`hurt` takes 2 arguments @ 9"]);
    // What's wrong inside one is said still.
    assert_eq!(
        problems(&program("hurt(\"a\", ref one, nope)")),
        [format!("{count}(\"a\", ref one, nope)"), "`nope` doesn't exist @ nope".to_owned()]
    );
}

/// What somebody who knows Python writes first is told what to write in its place, not only what's
/// wrong with it.
#[test]
fn everyday_python_is_told_what_to_write_here() {
    let lines = [
        (
            "stdout.print(names, end=\"\")",
            "write `stdout.write(text)`, which adds no new line after the text",
        ),
        (
            "stdout.print(1, 2, sep=\", \")",
            "write it as one f-string, as `f\"{first}, {second}\"`, or join a list of texts with `\", \".join(names)`",
        ),
        (
            "stdout.print(max(ages, key=ages.get))",
            "`get` is a method: call it, as `.get()`, or pass a function that calls it, as `(x) => ages.get(x)`",
        ),
        (
            "stdout.print(float(\"inf\"))",
            "write `math.INFINITY`, after `from std import math` at the top of the file",
        ),
        (
            "stdout.print(float(\"-Infinity\"))",
            "write `-math.INFINITY`, after `from std import math` at the top of the file",
        ),
        (
            "stdout.print(float(\"nan\"))",
            "write `math.NAN`, after `from std import math` at the top of the file",
        ),
        ("stdout.print(ages.ada)", "look a key up with brackets, as `ages[\"ada\"]`"),
        (
            "stdout.print(sorted(units))",
            "define `def <(self, other: ...)` for `Unit`, or say what to order by, as `key=(item) => item.name` does",
        ),
        (
            "unit: Unit = {\"name\": \"Ada\", \"kind\": \"cat\"}",
            "make one by its name, with each field by its own, as `Unit(name=...)`",
        ),
        (
            "stdout.print(names[0].endswith((\"a\", \"b\")))",
            "ask for each, as `name.endswith(\"a\") or name.endswith(\"b\")`",
        ),
        (
            "stdout.print(dict(ada=36))",
            "write it out, as `{\"ada\": 36}`, or make one from pairs, as `{key: value for key, value in pairs}`: an empty one is `dict[str, int]()`",
        ),
        ("stdout.print(clamp(3, 0, 2))", "write `min(max(x, low), high)`"),
        (
            "stdout.print(max(units, (unit) => unit.name))",
            "write `key=` before it, as `max(items, key=(item) => item.name)`",
        ),
        (
            "stdout.print(sum(units, key=(unit) => unit.name))",
            "write what to add up in its brackets, as `sum(item.size for item in items)`",
        ),
        (
            "all: list[Unit] = [(\"Ada\", \"cat\")]",
            "make one by its name, with each field by its own, as `Unit(name=...)`",
        ),
        (
            "stdout.print(None == names[0])",
            "take the test out: a str always holds a value, as its type has no `?`",
        ),
        (
            "mut found = [None] * 3\n    found[0] = 4\n    stdout.print(found)",
            "what holds only `None` takes nothing else: say what it may hold, as `mut found: list[int?] = [None] * 3`",
        ),
    ];
    for (line, help) in lines {
        let text = format!(
            "struct Unit:\n    name: str\n    kind: str\n\ndef main(stdout: Stdout):\n    names = [\"Ada\"]\n    ages = {{\"Ada\": 36}}\n    units = [Unit(\"Ada\", \"cat\")]\n    {line}\n"
        );
        let said = helps(&text);
        assert!(said.iter().any(|one| one == help), "{line}: {said:?}");
    }
}

/// A function that gives a value on some ways out alone is told which one gives nothing, one that
/// changes a constant where to keep what changes, and a method with no `self` to take it.
#[test]
fn a_function_is_told_which_way_out_gives_nothing() {
    let functions = [
        (
            "def kind(n: int) -> int:\n    if n == 1: return 1\n    elif n == 2: return 2\n",
            "say what it gives when no check holds: end it with an `else:` that returns an int",
        ),
        (
            "def kind(n: int) -> int:\n    for at in range(n):\n        if at > 2: return at\n",
            "say what it gives once the loop is done: `return` an int on a line after it",
        ),
        (
            "count = 0\n\ndef bump():\n    count += 1\n",
            "what a program changes is kept in `main`, as `mut count = ...`, and handed to what changes it, as `ref count`",
        ),
        (
            "struct Box:\n    held = 0\n\n    def get() -> int: return held\n",
            "a field is one value's own, and `get` has none: write `self` first in its parameters, then `self.held`, or give it a `held` of its own",
        ),
        (
            "def ordered(names: list[str]) -> list[str]:\n    mut kept = names\n    return kept.sort()\n",
            "write `return sorted(kept)`, which gives a new list and leaves `kept` as it was",
        ),
        (
            "def longer(names: list[str]) -> list[str]:\n    mut kept = names\n    return kept.append(\"Ada\")\n",
            "call it on a line of its own, then `return kept`",
        ),
        (
            "def load() -> int fails LoadError:\n    return 1\n",
            "declare it, as `error LoadError:` with its fields under it, or check the spelling",
        ),
        (
            "def later(ref size: int?):\n    match size:\n        case None: pass\n        case n: n += 1\n",
            "a `case` gives a copy: to change what's matched where it is, write `ref n` in the `case`, or make your own on a line under it, as `mut next = n`",
        ),
        (
            "def heal(self):\n    pass\n",
            "put `def heal` under a type's fields, 4 spaces in, or take a value by a name with its type, as `def heal(unit: Unit)`",
        ),
        (
            "struct Node:\n    value: int\n    next: Node\n\ndef first() -> Node: return Node(value=1)\n",
            "a `Node` that always holds another never ends: write its type as `Node?`, and pass `None` for the last",
        ),
    ];
    for (text, help) in functions {
        assert_eq!(helps(text), [help], "{text}");
    }
}

#[test]
fn an_arrow_function_that_doesnt_fit_where_it_goes_is_told_why() {
    let program = "
        prices = {'tea': 3, 'cake': 5}
        dearest = max(prices.items(), key=(name, price) => price)
        first = sorted([1, 2], key=(a, b) => a - b)
        told = label((found) => 'x')
        held = every([1, 2])
    ";
    let label = "def label(text: str) -> str:\n    return text\n\n\
        def every[T](items: Iterator[T]) -> list[T]:\n    return list(items)";
    assert_eq!(
        crate::in_main_after(label, program),
        [
            "this arrow function is given 1 value, but it names 2 @ (name, price) => price",
            "this arrow function is given 1 value, but it names 2 @ (a, b) => a - b",
            "a str goes here, not a function @ (found) => \"x\"",
            "`items` should be an Iterator, but this is a list[int] @ [1, 2]",
        ]
    );
}

/// A way to compare two items, `or` for what to use instead, and a type given to a function Fennec
/// doesn't have: each is told once, with what Fennec writes.
#[test]
fn what_another_language_calls_with_is_told_once() {
    let cases = [
        (
            "mut counts = [3, 1]\ncounts.sort((a, b) => a - b)\nstdout.print(counts)",
            "`sort` takes no arguments, but this gives it 1 @ (a, b) => a - b",
            "write what to order by as `key=`, as `units.sort(key=(unit) => unit.hp)`, with `reverse=True` for the largest first",
        ),
        (
            "count = int.parse('5') or 0\nstdout.print(count)",
            "this can fail, but nothing handles it @ int.parse(\"5\")",
            "`int.parse` can fail with `InvalidValue`: pass it up with `?` from a function that says `fails InvalidValue`, handle it with `except why:` and a block that uses `why`, or give a value in its place with `except`",
        ),
        (
            "stdout.print(isinstance(5, int))",
            "`isinstance` doesn't exist @ isinstance",
            "write `value is Circle`, which also narrows `value` to a `Circle` inside the `if`",
        ),
        (
            "stdout.print(len(512))",
            "an int has no method `len` @ len(512)",
            "text, a list and what else holds items have a length: a number's digits are counted as `len(str(count))`",
        ),
        (
            "stdout.print(abs('5'))",
            "a str has no method `abs` @ abs(\"5\")",
            "a number has one: read the text as a number first, as `abs(int.parse(text)?)`",
        ),
    ];
    for (body, problem, help) in cases {
        assert_eq!(in_main(body), [problem], "{body}");
        let body = body.replace('\'', "\"").replace('\n', "\n    ");
        assert_eq!(helps(&format!("def main(stdout: Stdout):\n    {body}\n")), [help], "{body}");
    }
}

/// What a queue is asked of in Python, and a field of a failure that's one of several.
#[test]
fn a_queue_and_a_failure_of_several_say_how_theyre_read() {
    let program = |body: &str| {
        format!(
            "from std.collections import Deque, PriorityQueue\n\n\
             error Bad:\n    at: int\n    why: str\n\nerror Worse:\n    why: str\n\n\
             def risky(n: int) -> int fails Bad | Worse:\n    if n == 0: fail Bad(1, \"a\")\n    fail Worse(\"b\")\n\n\
             def main(stdout: Stdout):\n    mut queue = PriorityQueue[str, int]()\n    mut line = Deque[int]()\n    \
             queue.push(\"a\", 1)\n    line.append(1)\n    {body}\n    stdout.print(queue.pop(), line.pop())\n"
        )
    };
    let cases = [
        ("stdout.print(queue.empty(), line.is_empty())", "write `len(x) == 0`"),
        ("queue.put(\"b\", 2)", "use `push`, as `queue.push(place, cost)`"),
        ("stdout.print(queue.get())", "use `pop()`"),
        ("stdout.print(line.front())", "use `first()`"),
        (
            "_ = risky(1) except why:\n        stdout.print(why.at)\n        return",
            "it's `Bad` or `Worse`: tell them apart with a `case` for each under the `except`, as `case Bad(at, why):`",
        ),
        (
            "_ = risky(1) except why:\n        stdout.print(why.code)\n        return",
            "it's `Bad` or `Worse`, and none has a `.code`: `str(...)` gives any of them as text",
        ),
    ];
    for (body, help) in cases {
        let mut told = helps(&program(body));
        told.dedup();
        assert_eq!(told, [help], "{body}");
    }
    let types = [
        (
            "def read() -> Generator[int]:\n    yield 1\n",
            "write `Iterator[int]`, with what it yields in the brackets",
        ),
        ("def run(step: func): pass\n", "write what it takes and what it gives back, as `(int) -> str`"),
    ];
    for (text, help) in types {
        assert_eq!(helps(text), [help], "{text}");
    }
}

/// A function with a value nothing is known of may be checked twice, and what each round says of
/// one place, here two of them that start together, is said once.
#[test]
fn a_chain_of_calls_that_each_change_a_value_is_told_once_of_each() {
    let program = "struct Pile[T]:\n    items = list[T]()\n\n    \
        def add(ref self, item: T) -> Pile[T]:\n        self.items.append(item)\n        return self\n\n\
        def main(stdout: Stdout):\n    \
        for key in list[int](): stdout.print(((n) => \"\" * n), \"\")\n    \
        mut pile = Pile[int]()\n    _ = pile.add(1).add(2).add(3)\n    \
        for at in [(\"a\",)]: stdout.print(at)\n";
    let told = problems(program);
    let chained: Vec<&String> = told.iter().filter(|problem| problem.starts_with("`add` changes")).collect();
    let said = "`add` changes its value, so call it on something held in a mut name @ pile.add(1)";
    assert_eq!(chained, [said, &format!("{said}.add(2)")]);
}

/// `list[Shape]([Square()])` says how a list given its items says its type, and what's in it is
/// checked as that type, so a list that mixes a union's types isn't told of as well.
#[test]
fn a_collection_given_its_items_says_where_its_type_goes() {
    let program = "struct Square:\n    side: int\n\nstruct Circle:\n    size: int\n\n\
        def main(stdout: Stdout):\n    \
        for shape in list[Square | Circle]([Square(1), Circle(2)]): stdout.print(shape)\n    \
        ages = dict[str, int]({\"ada\": \"old\"})\n    stdout.print(len(ages))\n";
    assert_eq!(
        problems(program),
        [
            "`list[Square | Circle]()` makes an empty one, so it takes nothing @ \
             list[Square | Circle]([Square(1), Circle(2)])",
            "`dict[str, int]()` makes an empty one, so it takes nothing @ dict[str, int]({\"ada\": \"old\"})",
        ]
    );
    assert_eq!(
        helps(program).first().map(String::as_str),
        Some("give the name its type, as `items: list[Square | Circle] = ...`")
    );
}
