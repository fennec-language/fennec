//! What builtins and the methods of built-in values give back, and what an arrow function
//! passed to one receives.

use crate::{helps, in_main, in_main_after, problems};

const ID_MAP: &str = "from std.collections import Table";

/// Checks `expression + int(1)` reports `expected` about the sum, which shows the expression's type.
/// A `1` alone would be a float beside one.
fn plus_one(setup: &str, expression: &str, expected: &str) {
    let program = format!("{setup}\nstdout.print({expression} + int(1))");
    let sum = format!("{expression} + int(1)").replace('\'', "\"");
    assert_eq!(in_main_after(ID_MAP, &program), [format!("{expected} @ {sum}")], "{expression}");
}

#[test]
fn methods_of_built_in_values_give_back_their_types() {
    let setup = "mut pool = Table[int]()\nid = pool.add(1)";
    plus_one(setup, "pool.ids()[0]", "can't use `+` on an Id and an int");
    plus_one(setup, "pool.items()[0][0]", "can't use `+` on an Id and an int");
    plus_one(setup, "pool.items()[0][1] / 2", "can't mix int and float in `+`");
    plus_one(setup, "'a'.lines()[0]", "can't use `+` on a str and an int");
    plus_one(setup, "'a'.replace('a', 'b')", "can't use `+` on a str and an int");
    plus_one(setup, "','.join(['a'])", "can't use `+` on a str and an int");
    plus_one(setup, "'a'.strip()", "can't use `+` on a str and an int");
    plus_one(setup, "'a'.startswith('a')", "can't use `+` on a bool and an int");
    plus_one(setup, "[1].count(1) / 2", "can't mix int and float in `+`");
    // `/` between ints gives a float, which is likely why it meets an int.
    let help =
        |body: &str| helps(&format!("def main(stdout: Stdout):\n    n = 1\n    stdout.print({body})\n"));
    let floor = "`/` always gives a float, even between ints; `//` divides ints and gives an int";
    assert_eq!(help("n < 7 / 3"), [floor]);
    assert_eq!(help("n + 7 / 3"), [floor]);
    assert_eq!(
        help("n < 2.5 + 1.0"),
        ["make the int a float with `float(...)`: `int(...)` on the float would drop what's after its point"]
    );
    // What `+=` changes stays an int, and no `float(...)` can go round it.
    let changed = "what this changes is an int and stays one: make it a float where it starts, as `0.0` rather than `0`, \
                   or give it an int, as `round(...)` does";
    assert_eq!(
        helps("def main():\n    mut n = 1\n    n += 1.5\n    mut rows = [1]\n    rows[0] *= 2.5\n"),
        [changed; 2]
    );
    plus_one(setup, "pool.modify(id, n => n)", "can't use `+` on a bool and an int");
    plus_one(setup, "stdout.write('a')", "can't use `+` on nothing and an int");
}

#[test]
fn removing_from_an_id_map_might_find_nothing() {
    let program = "
        mut pool = Table[int]()
        id = pool.add(1)
        stdout.print(pool.remove(id) + 1, pool[id] + 1)
    ";
    assert_eq!(in_main_after(ID_MAP, program), ["this might be None @ pool.remove(id)"]);
}

#[test]
fn builtins_give_back_their_types() {
    plus_one("", "list(set([1.5]))[0]", "can't mix int and float in `+`");
    assert_eq!(in_main("stdout.print(list(set())[0] + 1)"), Vec::<String>::new());
}

#[test]
fn arrow_functions_receive_the_items() {
    let program = "
        mut items = [1]
        mut pool = Table[str]()
        items.remove_where(n => n + 'a')
        items.sort(key=n => n + 'a')
        pool.remove_where(s => s + 1)
        _ = sorted(['a'], key=s => s + 1)
        _ = max((1, 2), key=n => n + 'a')
        _ = min('ab', key=c => c + 1)
        _ = sorted({1: 2}, key=k => k + 'a')
        _ = sorted(5, key=k => k + 'a')
    ";
    assert_eq!(
        in_main_after(ID_MAP, program),
        [
            "can't use `+` on an int and a str @ n + \"a\"",
            "can't use `+` on an int and a str @ n + \"a\"",
            "can't use `+` on a str and an int @ s + 1",
            "can't use `+` on a str and an int @ s + 1",
            "can't use `+` on an int and a str @ n + \"a\"",
            "can't use `+` on a str and an int @ c + 1",
            "can't use `+` on an int and a str @ k + \"a\"",
            "can't loop over an int @ 5",
        ]
    );
}

/// `max(low, high, key=...)` is told to be a list's: over texts and lists it passed the check, and
/// then didn't build, and over numbers it said nothing of `max`.
#[test]
fn a_key_goes_with_one_value_to_go_through() {
    let program = "
        def main(stdout: Stdout):
            low, high = 1, 2
            stdout.print(max(low, high, key=n => -n), min('aaa', 'bb', key=word => len(word)))
            stdout.print(max([low, high], key=n => -n), max(low, high))
    ";
    assert_eq!(
        problems(program),
        [
            "`max` with a `key=` goes through one value, and this gives it 2 @ max(low, high, key=n => -n)",
            "`min` with a `key=` goes through one value, and this gives it 2 @ min(\"aaa\", \"bb\", key=word => len(word))",
        ]
    );
    assert_eq!(
        helps(program),
        [
            "put them in a list, as `max([low, high], key=...)`",
            "put them in a list, as `min([\"aaa\", \"bb\"], key=...)`",
        ]
    );
}

/// `sorted` and a list's `sort` compare the items with `<`, as `min` and `max` do, so the items
/// need an order unless `key=` says what to compare, `reverse=` or not. Items that might be None
/// have none, and the help leaves the Nones out, as the last line does.
#[test]
fn sorted_and_sort_need_items_with_an_order_as_min_and_max_do() {
    let colors = "enum Color:\n    Red\n    Blue\n";
    let program = "
        mut colors = [Color.Blue, Color.Red]
        _ = sorted(colors)
        _ = sorted([Color.Blue], reverse=True)
        colors.sort()
        colors.sort(reverse=True)
        mut found: list[int?] = [1, None]
        _ = sorted(found)
        found.sort(reverse=True)
        _ = max(found)
        _ = sorted(colors, key=color => str(color))
        colors.sort(key=color => str(color), reverse=True)
        _ = sorted([item for item in found if item is not None])
    ";
    assert_eq!(
        in_main_after(colors, program),
        [
            "`sorted` compares its items with `<`, but `Color` can't be ordered @ sorted(colors)",
            "`sorted` compares its items with `<`, but `Color` can't be ordered @ sorted([Color.Blue], reverse=True)",
            "`sort` compares its items with `<`, but `Color` can't be ordered @ colors.sort()",
            "`sort` compares its items with `<`, but `Color` can't be ordered @ colors.sort(reverse=True)",
            "`sorted` compares its items with `<`, but an item might be None @ sorted(found)",
            "`sort` compares its items with `<`, but an item might be None @ found.sort(reverse=True)",
            "`max` compares its items with `<`, but an item might be None @ max(found)",
        ]
    );
    let helps =
        helps(&format!("{colors}\ndef main():\n    found: list[int?] = [1, None]\n    _ = sorted(found)\n"));
    assert_eq!(helps, ["leave the Nones out first, as `[item for item in found if item is not None]`"]);
}

/// A struct with no `def <` has no order for `sorted` either, and what `key=` gives is compared as
/// the items would be, so it needs an order too: not an enum, never None, and not nothing.
#[test]
fn a_struct_with_no_order_and_a_key_giving_none_are_refused_by_sorted_and_sort() {
    let paints = "enum Color:\n    Red\n    Blue\n\nstruct Point:\n    across: int\n\n\
                  struct Paint:\n    color: Color\n    age: int?\n";
    let program = "
        mut paints = [Paint(color=.Blue, age=None)]
        _ = sorted([Point(across=1)])
        _ = sorted(paints, key=paint => paint.color)
        paints.sort(key=paint => paint.age, reverse=True)
        _ = max(paints, key=paint => paint.color)
        _ = min(paints, key=paint => paint.age)
        _ = sorted(paints, key=paint => paint.age else 0)
        paints.sort(key=paint => str(paint.color))
        _ = sorted(paints, key=paint => stdout.print(paint.color))
    ";
    assert_eq!(
        in_main_after(paints, program),
        [
            "`sorted` compares its items with `<`, but `Point` can't be ordered @ sorted([Point(across=1)])",
            "`sorted` compares what `key=` gives with `<`, but `Color` can't be ordered @ paint => paint.color",
            "`sort` compares what `key=` gives with `<`, but it might be None @ paint => paint.age",
            "`max` compares what `key=` gives with `<`, but `Color` can't be ordered @ paint => paint.color",
            "`min` compares what `key=` gives with `<`, but it might be None @ paint => paint.age",
            "`sorted` compares what `key=` gives with `<`, but it gives nothing @ paint => stdout.print(paint.color)",
        ]
    );
    let helps = helps(&format!(
        "{paints}\ndef main():\n    paints = [Paint(color=.Blue, age=None)]\n    _ = sorted(paints, key=paint => paint.age)\n"
    ));
    assert_eq!(helps, ["give the key a default with `else`, so it's never None"]);
}

#[test]
fn an_else_chain_calls_methods_only_when_there_is_a_value() {
    let program = "
        found = {'a': 'b'}.get('a')
        stdout.print((found.upper() else '') + 'c')
        nothing = None
        stdout.print(nothing.upper() else '', nothing.upper())
        stdout.print(found.upper())
    ";
    assert_eq!(in_main(program), ["this might be None @ nothing", "this might be None @ found"]);
}

#[test]
fn local_names_hide_functions_with_the_same_name() {
    let program = "
        def size(a: int, b: int):
            a + b

        def main(stdout: Stdout):
            def size(n: int):
                n
            stdout.print(size(1))
    ";
    assert_eq!(problems(program), Vec::<String>::new());
}

#[test]
fn arguments_to_anything_are_checked() {
    let program = "
        value = 5
        value(missing)
        f = n => n
        f(also_missing)
    ";
    assert_eq!(
        in_main(program),
        [
            "an int can't be called @ value",
            "`missing` doesn't exist @ missing",
            "can't tell the type of `n` @ n => n",
            "`also_missing` doesn't exist @ also_missing",
        ]
    );
}

/// The imports the standard library tests below use.
const IMPORTS: &str = "from std.collections import Deque
from std.random import Random
from std.re import Regex, is_regex";

/// Like `plus_one`, for a program that imports from the standard library.
fn plus_one_imported(setup: &str, expression: &str, expected: &str) {
    let program = format!("{setup}\nstdout.print({expression} + int(1))");
    let sum = format!("{expression} + int(1)").replace('\'', "\"");
    assert_eq!(in_main_after(IMPORTS, &program), [format!("{expected} @ {sum}")], "{expression}");
}

#[test]
fn standard_library_methods_give_back_their_types() {
    let setup = "mut rng = Random(seed=1)\nword = Regex(r'\\w+')\nmut queue = Deque()";
    plus_one_imported(setup, "rng.randint(1, 6) / 2", "can't mix int and float in `+`");
    plus_one_imported(setup, "rng.random()", "can't mix int and float in `+`");
    plus_one_imported(setup, "rng.choice(['a'])", "can't use `+` on a str and an int");
    plus_one_imported(setup, "word.replace('a', 'b')", "can't use `+` on a str and an int");
    plus_one_imported(setup, "word.split('a')[0]", "can't use `+` on a str and an int");
    plus_one_imported(setup, "word.find_all('a')[0].start / 2", "can't mix int and float in `+`");
    plus_one_imported(setup, "len(queue) / 2", "can't mix int and float in `+`");
    plus_one_imported(setup, "is_regex('a')", "can't use `+` on a bool and an int");
}

#[test]
fn the_newer_modules_names_have_to_be_imported() {
    let program = "
        mut rng = Random(seed=1)
        mut queue = Deque()
        stdout.print(random_int(1, 2, 3, 4), Random(seed=2), Duration.millis(5))
    ";
    assert_eq!(
        in_main(program),
        [
            "`Random` doesn't exist @ Random",
            "`Deque` doesn't exist @ Deque",
            "`random_int` doesn't exist @ random_int",
            "`Duration` doesn't exist @ Duration",
        ]
    );
    assert_eq!(
        helps("def main(stdout: Stdout):\n    stdout.print(Duration())"),
        ["import it from std.time, like `from std.time import Duration`"]
    );
    // A module imported whole gives its names through it; `Clock` is a capability, which
    // `main` names without importing, like `Stdout`.
    let program = "
        from std import random

        def main(stdout: Stdout, clock: Clock):
            mut rng = random.Random(seed=1)
            stdout.print(rng.randint(1, 6), clock.now())
    ";
    assert_eq!(problems(program), Vec::<String>::new());
}

#[test]
fn a_tuple_in_brackets_is_one_type() {
    let setup = "pairs = list[(int, int)]()\nnames = dict[(int, int), str]()";
    plus_one(setup, "pairs[0]", "can't use `+` on a tuple and an int");
    plus_one(setup, "pairs[0][1] / 2", "can't mix int and float in `+`");
    plus_one(setup, "names[(1, 2)]", "can't use `+` on a str and an int");
}

#[test]
fn every_modules_names_have_to_be_imported() {
    let program = "
        position = Vec3(x=1.0)
        mut pool = Table[int]()
        stdout.print(sqrt(2.0), PI, floor(1.5), Path('a'), SoaList[int]())
    ";
    assert_eq!(
        in_main(program),
        [
            "`Vec3` doesn't exist @ Vec3",
            "`Table` doesn't exist @ Table",
            "`sqrt` doesn't exist @ sqrt",
            "`PI` doesn't exist @ PI",
            "`floor` doesn't exist @ floor",
            "`Path` doesn't exist @ Path",
            "`SoaList` doesn't exist @ SoaList",
        ]
    );
    assert_eq!(
        helps("def main(stdout: Stdout):\n    stdout.print(cos(0.0))"),
        ["import it from std.math, like `from std.math import cos`"]
    );
    // Through a module imported whole, its types can be built and used as types.
    let program = "
        from std import collections, math

        def main(stdout: Stdout):
            mut pool = collections.Table[int]()
            id = pool.add(1)
            stdout.print(math.sqrt(2.0) + 'a', math.PI + 'a', math.Vec3.zero().x + 'a', pool[id] + 'a')
    ";
    assert_eq!(
        problems(program),
        [
            "can't use `+` on a float and a str @ math.sqrt(2.0) + \"a\"",
            "can't use `+` on a float and a str @ math.PI + \"a\"",
            "can't use `+` on an f32 and a str @ math.Vec3.zero().x + \"a\"",
            "can't use `+` on an int and a str @ pool[id] + \"a\"",
        ]
    );
}

#[test]
fn capabilities_and_errors_need_no_import() {
    let program = "
        def read(fs: Fs, path: str) -> str:
            return fs.read_text(path) except why:
                case .NotFound(path=path):
                    path
                case _:
                    why.message()

        def main(stdout: Stdout, fs: Fs, clock: Clock):
            stdout.print(read(fs, 'a.txt'), InvalidValue('no'), ParseError('no', 1, 1), clock.now())
    ";
    assert_eq!(problems(program), Vec::<String>::new());
}

#[test]
fn file_system_methods_give_back_their_types() {
    let program = "
        def main(stdout: Stdout, fs: Fs):
            found = fs.metadata('a')?
            paths = fs.list_dir('.')?
            stdout.print(found.size + 'a', found.is_dir + 1, paths[0].name() + 1, fs.remove('a') + 1)
    ";
    assert_eq!(
        problems(program),
        [
            "can't use `+` on an int and a str @ found.size + \"a\"",
            "can't use `+` on a bool and an int @ found.is_dir + 1",
            "can't use `+` on a str and an int @ paths[0].name() + 1",
            "this is the result of something that can fail @ fs.remove(\"a\")",
        ]
    );
    let program = "def main(stdout: Stdout, fs: Fs):\n    stdout.print(fs.list_dir())";
    assert_eq!(problems(program), ["`list_dir` takes 1 argument, but this gives it 0 @ fs.list_dir()"]);
}

/// What a method takes by name past its plain arguments is listed when it's given one too many:
/// `net.post(url, data)` was told only that `post` is written `Net.post(str)`.
#[test]
fn one_argument_too_many_is_told_what_goes_by_name() {
    let program = "from std.net import NetError\n\n\
                   def main(net: Net) fails NetError:\n    _ = net.post('http://a.b', 'text')?\n";
    assert_eq!(problems(program), ["`post` takes 1 argument, but this gives it 2 @ \"text\""]);
    assert_eq!(
        helps(program),
        [
            "what else it takes goes by name: `body=`, `headers=`, `json=`, `most_body=`, `params=` and `timeout=`"
        ]
    );
}

#[test]
fn bytes_hold_ints_and_decode_to_text_that_might_fail() {
    let program = "
        def first(data: bytes) -> int:
            return data[0]

        def main(stdout: Stdout, fs: Fs):
            data = 'fox'.encode()
            saved = fs.read_bytes('save.bin')?
            stdout.print(first(data) + 'a', data[1:] + 1, [byte + 'a' for byte in saved])
            stdout.print(data.decode() + 'a', bytes(['a']), bytes(), fs.write_bytes('a', 'text'))
    ";
    assert_eq!(
        problems(program),
        [
            "can't use `+` on an int and a str @ first(data) + \"a\"",
            "can't use `+` on bytes and an int @ data[1:] + 1",
            "can't use `+` on an int and a str @ byte + \"a\"",
            "this is the result of something that can fail @ data.decode()",
            "`bytes`'s argument should be a list[int], but this is a list[str] @ [\"a\"]",
            "`write_bytes`'s argument should be bytes, but this is a str @ \"text\"",
        ]
    );
}

#[test]
fn reading_numbers_from_text_can_fail_and_characters_have_codes() {
    let program = "
        stdout.print(int.parse('4') + 1, float.parse('2.5') + 1.0, int(2.5) + 'a', float(2) + 'a')
        stdout.print('A'.code() + 'a', 'Fox'.codes()[0] + 'a', str.from_code(65) + 'a', str.from_code('A'))
    ";
    assert_eq!(
        in_main(program),
        [
            "this is the result of something that can fail @ int.parse(\"4\")",
            "this is the result of something that can fail @ float.parse(\"2.5\")",
            "can't use `+` on an int and a str @ int(2.5) + \"a\"",
            "can't use `+` on a float and a str @ float(2) + \"a\"",
            "can't use `+` on an int and a str @ \"A\".code() + \"a\"",
            "can't use `+` on an int and a str @ \"Fox\".codes()[0] + \"a\"",
            "this is the result of something that can fail @ str.from_code(65)",
            "the code should be an int, but this is a str @ \"A\"",
        ]
    );
    // A type's own `from_code` is its own; only `str.from_code` makes a character.
    let program = "
        struct Glyph:
            code: int

            def from_code(code: int) -> Glyph:
                return Glyph(code=code)

        def main(stdout: Stdout):
            stdout.print(Glyph.from_code(65).code + 1)
    ";
    assert_eq!(problems(program), Vec::<String>::new());
    assert_eq!(
        helps("def main(stdout: Stdout):\n    stdout.print(ord('A'), chr(65))"),
        [
            "a character's code is a method: write `c.code()`",
            "make a character from its code with `str.from_code(n)`",
        ]
    );
}

#[test]
fn arguments_and_input_are_text() {
    let program = "
        def main(stdout: Stdout, args: Args, stdin: Stdin):
            stdout.print([arg + 1 for arg in args], args[0] + 1, len(args) + 'a', args.program + 1)
            stdout.print(stdin.lines()[0] + 1, args['a'])
    ";
    assert_eq!(
        problems(program),
        [
            "can't use `+` on a str and an int @ arg + 1",
            "can't use `+` on a str and an int @ args[0] + 1",
            "can't use `+` on an int and a str @ len(args) + \"a\"",
            "can't use `+` on a str and an int @ args.program + 1",
            "can't use `+` on a str and an int @ stdin.lines()[0] + 1",
            "an index must be an int, not a str @ \"a\"",
        ]
    );
}

#[test]
fn a_regex_search_might_find_nothing() {
    let program = "stdout.print(Regex(r'a').search('b').text)";
    assert_eq!(in_main_after(IMPORTS, program), ["this might be None @ Regex(r\"a\").search(\"b\").text"]);
}

#[test]
fn patterns_written_in_the_program_are_checked() {
    assert_eq!(
        in_main_after(IMPORTS, "stdout.print(Regex(r'(a'))"),
        ["this pattern isn't valid: this `(` is never closed @ r\"(a\""]
    );
    // A pattern made while the program runs is checked as it's made, and one that isn't valid
    // stops the program, as any value that breaks a `where` rule does.
    let empty: [&str; 0] = [];
    assert_eq!(in_main_after(IMPORTS, "stdout.print(Regex('(' + 'a').search('a'))"), empty);
}

#[test]
fn a_clock_gives_instants() {
    let program = "
        def main(stdout: Stdout, clock: Clock):
            elapsed = clock.now() - clock.now()
            stdout.print(elapsed.nanos + 'a')
    ";
    assert_eq!(problems(program), ["can't use `+` on an int and a str @ elapsed.nanos + \"a\""]);
}

#[test]
fn a_std_function_written_in_fennec_has_to_be_imported() {
    let problems = problems("def main(stdout: Stdout):\n    stdout.print(lerp(0.0, 1.0, 0.5))\n");
    assert_eq!(problems, ["`lerp` doesn't exist @ lerp"]);
}

#[test]
fn a_std_function_written_in_fennec_is_checked_like_any_other() {
    let text = "from std.math import lerp\n\ndef main(stdout: Stdout):\n    stdout.print(lerp(0.0, 1.0))\n";
    assert!(problems(text).iter().any(|problem| problem.contains("amount")), "{:?}", problems(text));
}

/// Every builtin an editor offers says how it's called and what it does, since no file declares
/// one, and the table holds every name the checker takes as a builtin, `len` and `abs` among them.
#[test]
fn every_builtin_an_editor_offers_says_how_its_called_and_what_it_does() {
    for builtin in fennec_check::builtins().iter().filter(|builtin| builtin.offered) {
        assert!(!builtin.doc.is_empty() && !builtin.forms.is_empty(), "{}", builtin.name);
        assert!(builtin.signatures().all(|shown| shown.starts_with(builtin.name)), "{}", builtin.name);
    }
    let names: Vec<&str> = fennec_check::builtin_function_names().collect();
    for name in ["len", "abs", "sorted", "range", "u8", "Ok"] {
        assert!(names.contains(&name), "{name}");
        assert!(fennec_check::builtin(name).is_some(), "{name}");
    }
}

/// What `key=` gets has to be a function: `key=3` was taken, and then couldn't be built.
#[test]
fn a_key_has_to_be_a_function() {
    let program = "
        def main(stdout: Stdout):
            mut items = [3, 1]
            stdout.print(sorted(items, key=3))
            stdout.print(min(items, key='a'), max(items, key=None))
            items.sort(key=1.5)
    ";
    assert_eq!(
        problems(program),
        [
            "`sorted` calls its `key=` with each item, but this is an int @ 3",
            "`min` calls its `key=` with each item, but this is a str @ \"a\"",
            "`max` calls its `key=` with each item, but this is None @ None",
            "`sort` calls its `key=` with each item, but this is a float @ 1.5",
        ]
    );
    // A function by name says what it gives, as an arrow function does.
    let program = "
        def shown(item: int): pass

        def least(item: int) -> int?: return item if item > 1 else None

        def negated(item: int) -> int: return -item

        def same[T](item: T) -> T: return item

        def main(stdout: Stdout):
            items = [3, 1]
            stdout.print(sorted(items, key=shown), min(items, key=least))
            stdout.print(sorted(items, key=negated), max(items, key=same))
    ";
    assert_eq!(
        problems(program),
        [
            "`sorted` compares what `key=` gives with `<`, but it gives nothing @ shown",
            "`min` compares what `key=` gives with `<`, but it might be None @ least",
            "`same` has type parameters, so it can't be held as a value @ same",
        ]
    );
}

/// Each of these was told to turn it into a number, or nothing at all.
#[test]
fn a_value_that_isnt_a_number_is_told_what_to_do_with_it() {
    let setup = "struct Node:\n    n: int\n\ndef make() -> Node: Node(1)\n\n\
        def count(to: int) -> Iterator[int]:\n    for n in range(to): yield n\n\n\
        def change(ref n: int):\n    n += 1\n\n\
        def main(stdout: Stdout):\n    pair = (1, 2)\n    ages = {'Ann': 3}\n    seen = {1, 2}\n    names = ['Ann']\n";
    let nothing_holds =
        "nothing would hold the change: give it a name first, as `mut held = ...`, and change that";
    for (line, message, help) in [
        (
            "stdout.print(pair + 1)",
            "can't use `+` on a tuple and an int",
            "work on a tuple's parts, each with a name of its own, as `x, y = pair`",
        ),
        (
            "stdout.print(count(3) + 1)",
            "can't use `+` on an Iterator and an int",
            "go through its items with `for`, or make a list of them first, as `list(items)`",
        ),
        (
            "stdout.print(ages + ages)",
            "can't use `+` on a dict and a dict",
            "put one's items in the other, as `left.update(right)`",
        ),
        (
            "stdout.print(ages * 2)",
            "can't use `*` on a dict and an int",
            "work on its items one at a time, in a `for`",
        ),
        (
            "stdout.print(seen + 1)",
            "can't use `+` on a set and an int",
            "work on its items one at a time, in a `for`",
        ),
        (
            "stdout.print(names + 'Bo')",
            "can't use `+` on a list and a str",
            "put one more item in with `items.append(item)`, or join lists, as `items + [item]`",
        ),
        (
            "stdout.print(len(count(3)))",
            "an Iterator has no method `len`",
            "its items are made as they're asked for: make a list of them first, as `len(list(items))`",
        ),
        ("make().n = 3", "this can't be assigned to", nothing_holds),
        (
            "change(ref make().n)",
            "only a name, or a field or item of one, can be passed with `ref`",
            nothing_holds,
        ),
    ] {
        let program = format!("{setup}    {line}\n");
        let found = problems(&program);
        assert!(found.first().is_some_and(|first| first.starts_with(message)), "{line}: {found:?}");
        assert_eq!(helps(&program).first().map(String::as_str), Some(help), "{line}");
    }
}

/// Each was told to check `x`, whatever the value is called. An `else` goes where it covers the value:
/// `len(find(1)) else 0` doesn't.
#[test]
fn a_value_that_might_be_none_is_told_what_to_write_with_its_own_code() {
    let setup = "struct Box:\n    size: int?\n    tags: list[str]?\n\n\
        def find(at: int) -> str?: None if at == 1 else 'b'\n\n\
        def rows(at: int) -> list[str]?: None if at == 1 else ['b']\n\n\
        def show(text: str): pass\n\n\
        def main(stdout: Stdout):\n    box = Box(None, None)\n    maybe = find(1)\n    at = box.size\n";
    let checked = |path: &str, default: &str| {
        format!("check it first, as `if {path} is not None:`, or give a default, as `{default}`")
    };
    let given = |default: &str| {
        format!("give a default, as `{default}`, or give it a name and check that with `is not None`")
    };
    for (line, help) in [
        ("stdout.print('a' + maybe)", checked("maybe", "(maybe else ...)")),
        ("stdout.print(maybe > 'a')", checked("maybe", "(maybe else ...)")),
        ("stdout.print(-box.size)", checked("box.size", "(box.size else ...)")),
        ("stdout.print(box.tags[0])", checked("box.tags", "(box.tags else ...)")),
        ("stdout.print(find(1)[0])", given("(find(1) else ...)")),
        ("stdout.print(find(1) + 'a')", given("(find(1) else ...)")),
        ("show(maybe)", checked("maybe", "maybe else ...")),
        ("show(find(1))", given("find(1) else ...")),
        ("for tag in box.tags: stdout.print(tag)", checked("box.tags", "box.tags else ...")),
        ("stdout.print(len(maybe))", checked("maybe", "maybe else ...")),
        ("stdout.print(len(find(1)))", given("find(1) else ...")),
        ("stdout.print('a' in rows(1))", given("(rows(1) else ...)")),
        ("stdout.print(maybe in ['a'])", checked("maybe", "(maybe else ...)")),
        ("first, second = rows(1)", given("rows(1) else ...")),
        ("stdout.print(['a'][at])", checked("at", "at else ...")),
        (
            "stdout.print(find(1).upper())",
            "end the chain with `else` and a default, or give `find(1)` a name and check that with `is not None`"
                .to_owned(),
        ),
    ] {
        let program = format!("{setup}    {line}\n");
        assert_eq!(helps(&program), [help], "{line}");
    }
}

/// A loop's names take each item apart, and there's no one default for the items.
#[test]
fn an_item_that_might_be_none_has_no_parts_for_a_loops_names() {
    let program = "
        def pairs() -> list[(int, str)?]: [None, (1, 'a')]

        def main(stdout: Stdout):
            for low, high in pairs():
                stdout.print(low, high)
    ";
    assert_eq!(problems(program), ["each item here might be None, which has no parts @ pairs()"]);
    assert_eq!(
        helps(program),
        ["give the item one name, check it with `is not None`, and take its parts then"]
    );
}
