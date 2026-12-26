//! Every `def` that gives back a value writes its return type, and a `def` with no arrow
//! gives back nothing. Leaving the type out is a mistake whose fix writes it in, and
//! `-> None` is one whose fix removes it. Arrow functions never write one.

use fennec_check::Type;

use crate::{dedent, helps, problems, problems_as_written, returns};

/// A program with the fixes of its problems made, the way `fennec fix` makes them: round after
/// round, as each fix can show the next, like the `return` a return type written in asks for.
fn fixed(text: &str) -> String {
    let mut source = dedent(text);
    for _ in 0..4 {
        let Ok(module) = fennec_syntax::parse(&source) else { return source };
        let diagnostics = fennec_check::check(&module).err().unwrap_or_default();
        match fennec_syntax::apply_fixes(&source, 0, &diagnostics) {
            Some(changed) if changed != source => source = changed,
            _ => return source,
        }
    }
    source
}

#[test]
fn a_def_that_gives_back_a_value_writes_its_type() {
    let program = "
        struct Enemy:
            health = 100

            def hurt(self, amount: int):
                Enemy(health=self.health - amount)

            def +(self, other: Enemy):
                Enemy(health=self.health + other.health)

        def total(scores: list[int]):
            def double(n: int):
                n * 2
            sum(double(score) for score in scores)

        def main(stdout: Stdout):
            stdout.print(total([1, 2]), Enemy().hurt(5))
    ";
    assert_eq!(
        problems_as_written(program),
        [
            "`hurt` gives back an Enemy, so its return type has to be written @ def hurt(self, amount: int)",
            "`+` gives back an Enemy, so its return type has to be written @ def +(self, other: Enemy)",
            "`total` gives back an int, so its return type has to be written @ def total(scores: list[int])",
            "`double` gives back an int, so its return type has to be written @ def double(n: int)",
        ]
    );
    assert_eq!(
        fixed(program),
        dedent(
            "
            struct Enemy:
                health = 100

                def hurt(self, amount: int) -> Enemy:
                    return Enemy(health=self.health - amount)

                def +(self, other: Enemy) -> Enemy:
                    return Enemy(health=self.health + other.health)

            def total(scores: list[int]) -> int:
                def double(n: int) -> int:
                    return n * 2
                return sum(double(score) for score in scores)

            def main(stdout: Stdout):
                stdout.print(total([1, 2]), Enemy().hurt(5))
            "
        )
    );
}

#[test]
fn the_help_says_what_to_write() {
    let program = "def pair(n: int):\n    (n, 'a')\n";
    assert_eq!(
        crate::check_as_written(&dedent(program)).err().unwrap_or_default(),
        ["`pair` gives back a (int, str), so its return type has to be written @ def pair(n: int)"]
    );
    let source = dedent(program);
    let module = fennec_syntax::parse(&source).unwrap();
    let help: Vec<String> = fennec_check::check(&module)
        .err()
        .unwrap_or_default()
        .into_iter()
        .filter_map(|diagnostic| diagnostic.help)
        .collect();
    assert_eq!(
        help,
        [
            "write it after the parameters: `def pair(n: int) -> (int, str):`, or drop what its last line gives with `_ = ` before it"
        ]
    );
}

/// A return type is written in only where its file can name every type in it. In a program of two
/// files, the first imports `Deque` and the second doesn't, and each has a function giving back a
/// `Deque[int]` with no return type. The first's fix writes it in. The second's says to write it,
/// since `Deque` written there wouldn't be found. Once, a type any file imported counted, and the
/// fix wrote a name the second file couldn't use.
#[test]
fn a_return_type_is_written_in_only_where_its_file_can_name_it() {
    let first = "from std.collections import Deque\n\ndef made() -> Deque[int]:\n    return Deque.of([1, 2])\n\n\
                 def here():\n    return made()\n";
    let second = "def again():\n    return made()\n";
    let mut sources = fennec_syntax::Sources::new();
    let mut module = fennec_syntax::Module::default();
    for (path, text) in [("first.fen", first), ("second.fen", second)] {
        let base = sources.add(path, text);
        module.items.extend(fennec_syntax::parse_at(text, base).unwrap().items);
    }
    module.files = sources.spans();
    let help: Vec<String> = fennec_check::check(&module)
        .err()
        .unwrap_or_default()
        .into_iter()
        .filter_map(|said| said.help)
        .collect();
    assert_eq!(
        help,
        [
            "write it after the parameters: `def here() -> Deque[int]:`",
            "write the type it gives back after the parameters: `def again() -> <type>:`",
        ]
    );
}

#[test]
fn a_generator_gives_back_an_iterator() {
    let program = "
        def countdown(n: int):
            mut at = n
            while at > 0:
                yield at
                at -= 1
    ";
    assert_eq!(
        problems_as_written(program),
        ["`countdown` yields an int, so its return type has to be written @ def countdown(n: int)"]
    );
    assert!(fixed(program).starts_with("def countdown(n: int) -> Iterator[int]:"));
    let program = "def letters() -> Iterator[str]:\n    yield 'a'\n    yield 1\n";
    assert_eq!(
        problems_as_written(program),
        ["what `letters` yields should be a str, but this is an int @ 1"]
    );
    assert_eq!(
        returns("def letters() -> Iterator[str]:\n    yield 'a'\n", "letters"),
        Ok(Type::iterator(Type::Str))
    );
}

#[test]
fn an_arrow_to_none_is_removed() {
    let program = "
        def greet(stdout: Stdout) -> None:
            stdout.print('hi')

        def wave(stdout: Stdout) -> nothing:
            return stdout.print('o/')
    ";
    assert_eq!(
        problems_as_written(program),
        [
            "`greet` gives back nothing, so it has no arrow @ -> None",
            "`wave` gives back nothing, so it has no arrow @ -> nothing",
        ]
    );
    let fixed = fixed(program);
    assert!(
        fixed.contains("def greet(stdout: Stdout) :") && fixed.contains("def wave(stdout: Stdout) :"),
        "{fixed}"
    );
    assert_eq!(
        helps("def greet(stdout: Stdout) -> None:\n    stdout.print('hi')\n"),
        ["a `def` with no `->` gives back nothing: remove the arrow and what follows it"]
    );
    assert_eq!(
        returns("def f(n: int) -> None:\n    pass\n", "f").err().map(|problems| problems.len()),
        Some(1)
    );
}

#[test]
fn a_def_with_no_arrow_gives_back_nothing() {
    let program = "
        def log(stdout: Stdout, n: int):
            if n > 0:
                stdout.print(n)
                log(stdout, n - 1)

        def main(stdout: Stdout):
            log(stdout, 3)
            stdout.print(log(stdout, 1) + 1)
    ";
    assert_eq!(problems_as_written(program), ["can't use `+` on nothing and an int @ log(stdout, 1) + 1"]);
}

#[test]
fn arrow_functions_never_write_a_return_type() {
    let program = "
        def main(stdout: Stdout):
            stdout.print(sorted(['bb', 'a'], key=name => len(name)))
    ";
    assert_eq!(problems_as_written(program), Vec::<String>::new());
}

#[test]
fn a_type_the_program_cant_name_gets_no_fix() {
    let program = "
        from std.collections import Deque

        def queue():
            Deque.of([1])

        def pool():
            items = [1]
            items.index(1)
    ";
    let source = dedent(program);
    let module = fennec_syntax::parse(&source).unwrap();
    let diagnostics = fennec_check::check(&module).err().unwrap_or_default();
    let fixes: Vec<usize> = diagnostics.iter().map(|diagnostic| diagnostic.fixes.len()).collect();
    // Each its type and a `return` before the last line, which is the value it gives back.
    assert_eq!(fixes, [2, 2]);
    let program = "
        from std.collections import Table

        def pool():
            mut ids = Table[int]()
            id = ids.add(1)
            id
    ";
    let source = dedent(program);
    let module = fennec_syntax::parse(&source).unwrap();
    let diagnostics = fennec_check::check(&module).err().unwrap_or_default();
    assert_eq!(diagnostics.len(), 1);
    assert!(diagnostics.iter().all(|diagnostic| diagnostic.fixes.is_empty()), "{diagnostics:?}");
}

/// `len(x)` is a builtin, as in Python: it calls the value's own `len`, a built-in value's or
/// a type's `def len(self) -> int`, and gives an int.
#[test]
fn len_calls_the_values_own_len() {
    assert_eq!(
        problems(
            "
            struct Bag:
                items: list[int]

                def len(self) -> int:
                    return len(self.items)

            def main(stdout: Stdout):
                xs = [1, 2]
                bag = Bag(items=xs)
                stdout.print(len(xs) + len(xs + [3]), f\"{len({1: 2})}\", len(str(len('ab'))), len(bag) + 1)
            "
        ),
        Vec::<String>::new()
    );
    assert_eq!(
        problems_as_written(
            "def main(stdout: Stdout):\n    stdout.print(len('a') + 'b', len(1), len([1], [2]))"
        ),
        [
            "can't use `+` on an int and a str @ len(\"a\") + \"b\"",
            "an int has no method `len` @ len(1)",
            "`len` takes one value: `len(x)` @ len([1], [2])",
        ]
    );
    assert_eq!(
        helps("def main(stdout: Stdout):\n    stdout.print(sorted(['a'], key=len))"),
        ["`len` is called on a value: write `len(x)`, or `(x) => len(x)` to pass it"]
    );
}

/// A local can't take a builtin's name either, and the refusal says what the name is and a name
/// to take in its place, for what such a local likely holds.
#[test]
fn a_local_named_after_a_builtin_is_told_a_name_to_take() {
    let program = "def main(stdout: Stdout):\n    sum = 1\n    max = 2\n    len = 3\n    min = 4\n    \
                   range = 5\n    str = \"a\"\n    stdout.print(sum + max + len + min + range, str)\n";
    assert_eq!(
        problems_as_written(program),
        [
            "`sum` is a built-in function, so a local can't take its name: try `total` @ sum",
            "`max` is a built-in function, so a local can't take its name: try `largest` @ max",
            "`len` is a built-in function, so a local can't take its name: try `count` @ len",
            "`min` is a built-in function, so a local can't take its name: try `smallest` @ min",
            "`range` is a built-in function, so a local can't take its name: try `span` @ range",
            "`str` is a built-in type, so a local can't take its name: try `text` @ str",
        ]
    );
}

/// A program with the rename fixes `fennec fix` makes for locals named after builtins made, round
/// after round.
fn reserved_renamed(text: &str) -> String {
    let mut source = dedent(text);
    for _ in 0..4 {
        let mut sources = fennec_syntax::Sources::new();
        let base = sources.add("program.fen", source.as_str());
        let Ok(parsed) = fennec_syntax::parse_at(&source, base) else { return source };
        let mut module = parsed;
        module.files = sources.spans();
        let diagnostics = fennec_check::check(&module).err().unwrap_or_default();
        let diagnostics = fennec_check::with_fixes(diagnostics, &module, &sources);
        match fennec_syntax::apply_fixes(&source, base, &diagnostics) {
            Some(changed) if changed != source => source = changed,
            _ => return source,
        }
    }
    source
}

/// `fennec fix` renames a local named after a builtin to the name its refusal says, everywhere in
/// its function, an f-string's braces included. A parameter keeps its name, since a call can
/// give it by name, and so does a local whose new name the function has already.
#[test]
fn fix_renames_a_local_named_after_a_builtin_through_its_function() {
    let program = "
        def tally(prices: list[int]) -> int:
            mut sum = 0
            for price in prices:
                sum += price
            return sum

        def clamp(value: int, max: int) -> int:
            if value < max:
                return value
            return max

        def counted(words: list[str]) -> str:
            mut len = 0
            for word in words:
                len += 1
            return f\"{len} words\"

        def taken(prices: list[int]) -> int:
            total = 1
            sum = total + 1
            return sum

        def main(stdout: Stdout):
            for range in [1, 2]:
                stdout.print(range)
            stdout.print(tally([1, 2]), clamp(5, max=3), counted([\"a\"]), taken([]))
    ";
    let expected = "
        def tally(prices: list[int]) -> int:
            mut total = 0
            for price in prices:
                total += price
            return total

        def clamp(value: int, max: int) -> int:
            if value < max:
                return value
            return max

        def counted(words: list[str]) -> str:
            mut count = 0
            for word in words:
                count += 1
            return f\"{count} words\"

        def taken(prices: list[int]) -> int:
            total = 1
            sum = total + 1
            return sum

        def main(stdout: Stdout):
            for span in [1, 2]:
                stdout.print(span)
            stdout.print(tally([1, 2]), clamp(5, max=3), counted([\"a\"]), taken([]))
    ";
    assert_eq!(reserved_renamed(program), dedent(expected));
}

/// A test's locals are renamed like a function's.
#[test]
fn fix_renames_a_local_in_a_test_too() {
    assert_eq!(
        reserved_renamed(
            "def main():\n    pass\n\ntest \"adds\":\n    sum = 1 + 2\n    assert sum == 3\n\n\
             test \"keeps\" for max: int:\n    assert max == max\n"
        ),
        "def main():\n    pass\n\ntest \"adds\":\n    total = 1 + 2\n    assert total == 3\n\n\
         test \"keeps\" for max: int:\n    assert max == max\n"
    );
}

/// Only the local is renamed: not a word like it in a text, those inside an f-string's braces among
/// them. Where the name is written as a type, or an f-string shows it, the local keeps it, since a new
/// one would change more than the name. A text's own lines at the left margin don't end the function.
#[test]
fn a_rename_of_a_local_leaves_texts_and_types() {
    let renamed = |body: &str| reserved_renamed(&format!("def main(stdout: Stdout):\n{body}"));
    let written = |body: &str| format!("def main(stdout: Stdout):\n{body}");
    for (before, after) in [
        (
            "    sum = 3\n    prices = {\"sum\": 4}\n    stdout.print(f\"{prices[\"sum\"]} {sum} {f\"{sum}\"}\")\n",
            "    total = 3\n    prices = {\"sum\": 4}\n    stdout.print(f\"{prices[\"sum\"]} {total} {f\"{total}\"}\")\n",
        ),
        (
            "    set = {1}\n    stdout.print(\"\"\"\nset\n\"\"\", set)\n",
            "    seen = {1}\n    stdout.print(\"\"\"\nset\n\"\"\", seen)\n",
        ),
        (
            "    list = [1]\n    count = [3][list[0] - 1]\n    stdout.print(count)\n",
            "    items = [1]\n    count = [3][items[0] - 1]\n    stdout.print(count)\n",
        ),
    ] {
        assert_eq!(renamed(before), written(after));
    }
    for kept in [
        "    sum = 3\n    stdout.print(f\"{sum=}\")\n",
        "    sum = 3\n    stdout.print(f\"{f\"a sum {sum}\"}\")\n",
        "    int = 3\n    size: int = int\n    stdout.print(size)\n",
        "    int = 3\n    stdout.print(int, dict[str, int]())\n",
        "    int = 3\n    stdout.print(int, Table[int]().len())\n",
        "    int = 3\n    stdout.print(int, first[int]([]))\n",
    ] {
        assert_eq!(renamed(kept), written(kept));
    }
}

/// A top-level function, type or constant can't take a builtin's name, as a local can't: a
/// `def len` would hide the language's `len` everywhere it's seen, a dependency's code included.
/// A method or a field may, as `len(x)` calls `x.len()`.
#[test]
fn a_top_level_name_cant_be_a_builtins() {
    assert_eq!(
        problems_as_written(
            "def len(text: str) -> int:\n    return 99\n\nstruct range:\n    low: int\n\nenum min:\n    One\n\n\
             error max:\n    why: str\n\ninterface str:\n    def shown(self) -> int\n\ntype list = int\n\n\
             def main(stdout: Stdout):\n    stdout.print(1)\n"
        ),
        [
            "`len` is a builtin's name, which a function can't take @ def len(text: str) -> int",
            "`range` is a builtin's name, which a type can't take @ struct range",
            "`min` is a builtin's name, which a type can't take @ enum min",
            "`max` is a builtin's name, which a type can't take @ error max",
            "`str` is a builtin's name, which an interface can't take @ interface str:\n    def shown(self) -> int\n\n",
            "`list` is a builtin's name, which a type can't take @ type list = int",
        ]
    );
    assert_eq!(
        problems_as_written(
            "struct Box:\n    len: int\n\n    def sum(self) -> int:\n        return self.len\n\n\
             def main(stdout: Stdout):\n    stdout.print(Box(len=2).sum())\n"
        ),
        Vec::<String>::new()
    );
    // A type parameter can't either: `int` there would mean the builtin all the same
    // (fennec#2832).
    assert_eq!(
        problems_as_written(
            "def same[int](value: int) -> int:\n    return value\n\nstruct Held[str]:\n    item: str\n\n\
             def main(stdout: Stdout):\n    stdout.print(same(3))\n"
        ),
        [
            "`int` is a builtin's name, which a type parameter can't take @ int",
            "`str` is a builtin's name, which a type parameter can't take @ str",
        ]
    );
}

/// `x.len()` and `x.abs()` on a value, the forms before 2026-11-11, are refused with what to
/// write: `len` and `abs` are builtins. A type's own `def len` is still how `len(x)` reaches it.
#[test]
fn a_len_or_abs_method_on_a_value_is_refused() {
    assert_eq!(
        problems_as_written(
            "struct Bag:\n    items: list[int]\n\n    def len(self) -> int:\n        return len(self.items)\n\n\
             def main(stdout: Stdout):\n    bag = Bag(items=[1])\n    below = -2\n    stdout.print([1, 2].len(), bag.len(), below.abs(), len(bag))\n"
        ),
        [
            "`len` is a builtin, written `len(x)`, as in Python @ [1, 2].len()",
            "`len` is a builtin, written `len(x)`, as in Python @ bag.len()",
            "`abs` is a builtin, written `abs(x)`, as in Python @ below.abs()",
        ]
    );
}

/// `abs(x)` is a builtin the same way: it gives back a number of the type it's given.
#[test]
fn abs_calls_the_values_own_abs() {
    assert_eq!(
        problems(
            "
            def main(stdout: Stdout):
                x = -2
                stdout.print(abs(x), abs(-3), abs(x * 2 if x > 0 else 1), abs(abs(x)), abs(-1.5) + 0.5)
            "
        ),
        Vec::<String>::new()
    );
    assert_eq!(
        problems_as_written("def main(stdout: Stdout):\n    stdout.print(abs(1) + 'a', abs(1.5) + int(1))"),
        [
            "can't use `+` on an int and a str @ abs(1) + \"a\"",
            "can't mix int and float in `+` @ abs(1.5) + int(1)"
        ]
    );
    assert_eq!(
        helps("def main(stdout: Stdout):\n    stdout.print(sorted([1], key=abs))"),
        ["`abs` is called on a value: write `abs(x)`, or `(x) => abs(x)` to pass it"]
    );
}

#[test]
fn a_function_that_says_it_gives_back_a_value_cant_run_off_its_end() {
    let looped = "
        def all(n: int) -> list[int]:
            mut found = []
            for at in range(n):
                found.append(at)
    ";
    let problems = problems_as_written(looped);
    assert_eq!(problems.len(), 1, "{problems:?}");
    assert!(problems[0].contains("but its last line gives back nothing"), "{problems:?}");

    let failing = "
        error TooBig:
            limit: int

        def word(n: int) -> str fails TooBig:
            if n > 2: fail TooBig(limit=2)
            return \"\"

        def all(n: int) -> list[str] fails TooBig:
            mut found = []
            for at in range(n):
                found.append(word(at)?)
    ";
    assert_eq!(problems_as_written(failing).len(), 1, "a function that can fail too");
}

#[test]
fn leaving_on_every_path_is_giving_something_back() {
    let fine = "
        def sign(n: int) -> int:
            if n < 0:
                return -1
            else:
                return 1

        def forever(n: int) -> int:
            while True:
                if n > 0: return n
    ";
    assert_eq!(problems_as_written(fine), Vec::<String>::new());
}

#[test]
fn a_last_line_after_leaving_on_every_path_still_takes_the_return_type() {
    let fine = "
        def load(n: int) -> list[str]:
            if n > 0:
                return [\"a\"]
            else:
                return [\"b\"]
            return []
    ";
    assert_eq!(problems_as_written(fine), Vec::<String>::new());
}

#[test]
fn a_bare_return_cant_stand_for_a_value() {
    let problems = problems_as_written(
        "
        def f(n: int) -> int:
            if n > 0:
                return
            return n
    ",
    );
    assert_eq!(problems.len(), 1, "{problems:?}");
    assert!(problems[0].contains("but this gives back nothing"), "{problems:?}");
    assert_eq!(problems_as_written("def g(n: int):\n    if n > 0:\n        return\n"), Vec::<String>::new());
}

/// A `def` with no arrow gives nothing back, so its last line drops what it gives as any other line
/// would, and says so. One made for what it changes is told of `_ =`, not of a return type.
#[test]
fn a_call_that_changes_something_at_the_end_of_a_def_with_no_arrow_drops_its_value() {
    let text = "struct Board:\n    scores: list[int]\n\n    def add(ref self, score: int) -> int:\n        \
        self.scores.append(score)\n        return len(self.scores)\n\n\
        def bump(ref items: list[int]) -> int:\n    items.append(1)\n    return len(items)\n\n\
        def record(ref board: Board):\n    board.add(1)\n\n\
        def grow(ref items: list[int]):\n    bump(ref items)\n";
    let empty: [&str; 0] = [];
    assert_eq!(
        problems_as_written(text),
        [
            "this gives back an int, and nothing uses it @ board.add(1)",
            "this gives back an int, and nothing uses it @ bump(ref items)",
        ]
    );
    let thrown =
        text.replace("    board.add(1)", "    _ = board.add(1)").replace("    bump(", "    _ = bump(");
    assert_eq!(problems_as_written(&thrown), empty);
    let declared = "error Full:\n    pass\n\n";
    for (def, dropped) in [
        (
            "def f(ref line: list[int]) fails Full:\n    if len(line) > 3: fail Full()\n    line.pop()\n",
            "line.pop()",
        ),
        ("def f(ref line: list[int]):\n    if len(line) > 3:\n        line.pop()\n", "line.pop()"),
        ("def f(line: shared list[int]):\n    lock ref line:\n        line.pop()\n", "line.pop()"),
        ("def f(line: list[int]) -> Iterator[int]:\n    yield 1\n    len(line)\n", "len(line)"),
        (
            "def f():\n    def cut(ref line: list[int]):\n        line.pop()\n    mut line = [1]\n    cut(ref line)\n",
            "line.pop()",
        ),
    ] {
        let program = format!("{declared}{def}");
        let gives = if dropped == "len(line)" { "an int" } else { "an int?" };
        let said = format!("this gives back {gives}, and nothing uses it @ {dropped}");
        assert_eq!(problems_as_written(&program), [said], "{def}");
        let thrown = program.replace(&format!(" {dropped}"), &format!(" _ = {dropped}"));
        assert_eq!(problems_as_written(&thrown), empty, "{def}");
    }
}

/// `remove` there says what it does anywhere else: that `discard` gives nothing back.
#[test]
fn a_remove_at_the_end_of_a_def_with_no_arrow_is_told_of_discard() {
    let text = "def drop(ref items: list[int]):\n    items.remove(1)\n";
    let said = helps(text);
    assert!(said.iter().any(|help| help.contains("write `discard`")), "{said:?}");
}

#[test]
fn a_value_at_the_end_of_a_def_with_no_arrow_still_needs_its_type() {
    let text = "def size(items: list[int]):\n    len(items)\n\ndef main(stdout: Stdout):\n    stdout.print(size([1]))\n";
    assert_eq!(
        problems_as_written(text),
        ["`size` gives back an int, so its return type has to be written @ def size(items: list[int])"]
    );
}

#[test]
fn a_last_match_whose_cases_all_leave_gives_back_what_they_do() {
    let source = "enum Order:\n    Hold\n    Move\n\ndef pick(n: int) -> Order:\n    match n:\n        case 0:\n            return .Hold\n        case _:\n            return .Move\n";
    assert_eq!(problems_as_written(source), Vec::<String>::new());
    let wrong = "def pick(n: int) -> str:\n    match n:\n        case 0:\n            return 1\n        case _:\n            return \"a\"\n";
    assert_eq!(problems_as_written(wrong).len(), 1, "{:?}", problems_as_written(wrong));
    let falls = "def pick(n: int) -> str:\n    match n:\n        case 0:\n            return \"a\"\n        case _:\n            return n + 1\n";
    assert_eq!(problems_as_written(falls).len(), 1, "{:?}", problems_as_written(falls));
}

/// A case that ends in a `with` block whose body returns leaves too, as a plain `return` does,
/// so a last `match` of such cases gives back what they do. A `with` whose body can get past
/// its end doesn't.
#[test]
fn a_last_match_whose_cases_end_in_a_with_that_returns_gives_back_what_they_do() {
    let source = "struct Session:\n    log: str\n\nstruct Lite:\n    name: str\n\n    def session(self) -> with Session:\n        lend Session(log=\"lite\") except:\n            pass\n\n\
        def pick(store: Lite, n: int) -> int:\n    match n:\n        case 0:\n            with store.session() as session:\n                return len(session.log)\n        case _:\n            with store.session() as session:\n                if n > 1:\n                    return 2\n                else:\n                    return 3\n";
    assert_eq!(problems_as_written(source), Vec::<String>::new());
    let falls = source.replace("                    return 3\n", "                    pass\n");
    assert_eq!(problems_as_written(&falls).len(), 1, "{:?}", problems_as_written(&falls));
}

/// A source's own names are hidden in its caller with only the uses they mean: a call naming a
/// parameter of the source's own nested function still names it, and a function the source calls
/// that has a name it also binds, in a comprehension, is still called. Before, each was refused
/// once written in, as the call's parameter or the function wasn't found.
#[test]
fn a_source_written_in_keeps_the_calls_it_makes_as_they_were() {
    let written_in = |source: &str| -> Vec<String> {
        let mut module = fennec_syntax::parse(source).unwrap();
        let checked = fennec_check::check_and_resolve(&mut module);
        checked.err().unwrap_or_default().iter().map(|problem| problem.message.clone()).collect()
    };
    let named = "def opened() -> with int:\n    def scaled(value: int, by=2) -> int:\n        return value * by\n    lend scaled(5, by=3)\n\n\
        def main(stdout: Stdout):\n    with opened() as got:\n        stdout.print(got)\n";
    assert_eq!(written_in(named), Vec::<String>::new());
    let free = "def total(items: list[int]) -> int:\n    return sum(items)\n\n\
        def opened() -> with int:\n    groups = [[1, 2], [3]]\n    sizes = [len(total) for total in groups]\n    lend total(sizes)\n\n\
        def main(stdout: Stdout):\n    with opened() as got:\n        stdout.print(got)\n";
    assert_eq!(written_in(free), Vec::<String>::new());
}

/// `fennec fix` never adds a `return` inside a block that ends with its value, as an `except`
/// block's, a `match`'s or a `lock`'s does: there it would leave the function, and skip what
/// follows. It adds one to the function's own last line alone.
#[test]
fn fix_adds_no_return_inside_a_block_that_gives_its_value() {
    let program = "
        def load(text: str) -> int:
            value = int.parse(text) except why:
                len(why.notes())
            word = match value:
                case 0: 10
                case _: value
            shared count = word
            held = lock count as ref c:
                c += 1
                c
            held + word
    ";
    let found = fixed(program);
    assert_eq!(found, dedent(program).replace("    held + word", "    return held + word"));
    assert_eq!(problems_as_written(&found), Vec::<String>::new());
}

/// A `while True:` is left by a `break` written in a line, as `item = first(items) else break` or in
/// a condition, as by one on a line of its own, so a function whose body ends with one has to
/// return after it. It was taken for a loop nothing leaves, and what ran after it was whatever
/// came next in memory. A `break` in the body of a loop inside it leaves only that one.
#[test]
fn a_forever_loop_left_from_inside_a_line_has_an_end() {
    let source = |lines: &str| {
        format!(
            "def first(items: list[int]) -> int?:\n    return items[0] if len(items) > 0 else None\n\n\
            def last(items: list[int]) -> int:\n    while True:\n{lines}"
        )
    };
    let refused = |lines: &str| problems_as_written(&source(lines)).len();
    assert_eq!(refused("        item = first(items) else break\n        assert item > 0\n"), 1);
    assert_eq!(refused("        if (first(items) else break) > 1:\n            return 2\n"), 1);
    assert_eq!(refused("        assert abs(first(items) else break) > 0\n"), 1);
    assert_eq!(refused("        for n in range(first(items) else break):\n            assert n >= 0\n"), 1);
    assert_eq!(refused("        if len(items) > 1:\n            break\n"), 1);
    assert_eq!(refused("        item = first(items) else return 0\n        assert item > 0\n"), 0);
    assert_eq!(
        refused(
            "        for item in items:\n            n = first(items) else break\n            assert n > item\n"
        ),
        0
    );
}

/// An `except why:` or `else:` block can end in a `with` whose own block always leaves, by any way
/// out, and still needs no value once the source is written in. It was refused then as a mistake in
/// the compiler: the way out taken again after the source's cleanup asked which it was, and so
/// could seem to go on, or not to use `why`.
#[test]
fn a_block_that_ends_in_a_with_that_leaves_still_leaves_once_written_in() {
    let written_in = |source: &str| -> Vec<String> {
        let mut module = fennec_syntax::parse(source).unwrap();
        let checked = fennec_check::check_and_resolve(&mut module);
        let mut found: Vec<String> =
            checked.err().unwrap_or_default().iter().map(|problem| problem.message.clone()).collect();
        if found.is_empty() {
            let emitted = fennec_check::check_to_emit(&module);
            found.extend(emitted.err().unwrap_or_default().iter().map(|problem| problem.message.clone()));
        }
        found
    };
    let program = |block: &str, in_loop: bool| {
        let (pad, start) = if in_loop { ("        ", "    for _ in range(2):\n") } else { ("    ", "") };
        let block: Vec<String> = block.lines().map(|line| format!("{pad}        {line}\n")).collect();
        let block = block.concat();
        format!(
            "error Lost:\n    name: str\n\ndef find(n: int) -> int fails Lost:\n    if n > 2: fail Lost(\"big\")\n    return n\n\n\
            def ward(name: str) -> with str:\n    lend name\n\n\
            def tried(n: int) -> int fails Lost:\n    mut total = 0\n{start}{pad}size = find(n) except why:\n{pad}    with ward(why.name) as held:\n{block}{pad}total += size\n    return total\n\n\
            def main(stdout: Stdout) fails Lost:\n    stdout.print(tried(1)?)\n"
        )
    };
    let empty: [&str; 0] = [];
    let returns = "return len(held)\n";
    let either = "if held == \"\": return 1\nelse: fail Lost(held)\n";
    let forever = "while True:\n    if len(held) < 9: return 2\n";
    let within = "with ward(held) as deeper:\n    return len(deeper)\n";
    for block in [returns, either, forever, within, "fail Lost(held)\n"] {
        assert_eq!(written_in(&program(block, false)), empty, "{block}");
        assert_eq!(written_in(&program(block, true)), empty, "{block}");
    }
    let four = "match len(held):\n    case 1: break\n    case 2: return 2\n    case 3: fail Lost(held)\n    case _: continue\n";
    let nested = "with ward(held) as deeper:\n    if deeper == \"\": break\n    continue\n";
    for block in ["break\n", "continue\n", "if held == \"\": break\nelse: return 1\n", four, nested] {
        assert_eq!(written_in(&program(block, true)), empty, "{block}");
    }
}

/// A function's last line can be a `with` whose block always leaves, however it does: by a `match`
/// that returns or fails in every case, or with a line after the one that leaves. Each passed the
/// check as written, and was a mistake in the compiler once the source was written in.
#[test]
fn a_function_that_ends_in_a_with_that_leaves_has_its_value() {
    let blocks = [
        "match n:\n    case 0: fail Lost(\"zero\")\n    case _: fail Lost(held)\n",
        "match n:\n    case 0: return 0\n    case _: return len(held)\n",
        "match n:\n    case 0: return 0\n    case _: fail Lost(held)\n",
        "match n:\n    case 0:\n        return 0\n        assert held == \"a\"\n    case _: fail Lost(held)\n",
        "return len(held)\nassert held == \"a\"\n",
        "if n == 0:\n    return 0\nelse:\n    fail Lost(held)\nassert held == \"a\"\n",
        "mut k = n\nwhile True:\n    k += 1\n    if k > 3: return len(held)\n",
    ];
    let places = [
        ("    with ward(\"a\") as held:\n", 8, ""),
        ("    with ward(\"a\") as held:\n", 8, "    assert n == 1\n"),
        ("    with ward(\"b\") as other:\n        with ward(other) as held:\n", 12, ""),
        ("    if n > 5:\n        return 5\n    else:\n        with ward(\"a\") as held:\n", 12, ""),
        (
            "    match n:\n        case 5: return 5\n        case _:\n            with ward(\"a\") as held:\n",
            16,
            "",
        ),
        ("    shared count = n\n    lock count:\n        with ward(\"a\") as held:\n", 12, ""),
    ];
    for (before, by, after) in places {
        for block in blocks {
            let pad = " ".repeat(by);
            let lines: Vec<String> = block.lines().map(|line| format!("{pad}{line}\n")).collect();
            let lines = lines.concat();
            let source = format!(
                "error Lost:\n    name: str\n\ndef ward(name: str) -> with str:\n    lend name\n\n\
                def tried(n: int) -> int fails Lost:\n{before}{lines}{after}\n\
                def main(stdout: Stdout) fails Lost:\n    stdout.print(tried(1)?)\n"
            );
            let mut module = fennec_syntax::parse(&source).unwrap();
            assert_eq!(fennec_check::check_and_resolve(&mut module).err(), None, "{source}");
            assert_eq!(fennec_check::check_to_emit(&module).err(), None, "{source}");
        }
    }
}

/// A `with` gives its block's last value wherever a block gives one, as a `match` case does: written
/// in, the value is held till the source's own code has run. Each passed the check as written, and
/// was a mistake in the compiler once the source was written in.
#[test]
fn a_with_gives_its_blocks_value_where_a_block_gives_one() {
    let blocks = [
        ("int", "len(held)\n"),
        ("int?", "None if held == \"\" else 1\n"),
        ("list[str]", "[]\n"),
        ("int", "if held == \"\": return 0\nlen(held)\n"),
        ("int", "if held == \"\":\n    fail Lost(held)\nelif n > 1:\n    1\nelse:\n    2\n"),
        ("int", "match n:\n    case 0: return 0\n    case _: len(held)\n"),
        ("int", "with ward(held) as deeper:\n    len(deeper)\n"),
    ];
    let places = [
        ("    given: TYPE = match n:\n        case 1:\n            with ward(\"a\") as held:\n", 16),
        ("    shared count = n\n    given: TYPE = lock count:\n        with ward(\"a\") as held:\n", 12),
    ];
    for (before, by) in places {
        for (ty, block) in blocks {
            let pad = " ".repeat(by);
            let lines: Vec<String> = block.lines().map(|line| format!("{pad}{line}\n")).collect();
            let other = if before.contains("match") {
                if ty == "list[str]" { "        case _: []\n" } else { "        case _: 0\n" }
            } else {
                ""
            };
            let source = format!(
                "error Lost:\n    name: str\n\ndef ward(name: str) -> with str:\n    lend name\n\n\
                def tried(n: int) -> int fails Lost:\n{}{}{other}    assert given == given\n    return 1\n\n\
                def main(stdout: Stdout) fails Lost:\n    stdout.print(tried(1)?)\n",
                before.replace("TYPE", ty),
                lines.concat(),
            );
            let mut module = fennec_syntax::parse(&source).unwrap();
            assert_eq!(fennec_check::check_and_resolve(&mut module).err(), None, "{source}");
            assert_eq!(fennec_check::check_to_emit(&module).err(), None, "{source}");
        }
    }
}

/// A generator gives its items with `yield`, so a call on its last line gives nothing, wherever its
/// `yield`s are. One with them all inside a loop was told to `return` the call.
#[test]
fn a_generator_can_end_in_a_call() {
    for block in ["for i in range(2):\n        yield i", "if at > 1:\n        yield at", "yield at"] {
        let source = format!(
            "def each(at: int, stdout: Stdout) -> Iterator[int]:\n    {block}\n    stdout.print('done')\n"
        );
        assert_eq!(problems_as_written(&source), Vec::<String>::new(), "{source}");
    }
}

/// A last line that happens to give something is told how to be dropped too, and in `main`, whose
/// value is the program's exit code, that alone. The type went after a `fails`, where the file no
/// longer parsed.
#[test]
fn a_last_line_that_gives_a_value_by_chance_is_told_how_to_drop_it() {
    let program = "def found(n: int) fails InvalidValue:\n    return n\n";
    assert_eq!(
        helps_as_written(program),
        ["write it after the parameters: `def found(n: int) -> int fails InvalidValue:`"]
    );
    assert_eq!(fixed(program), program.replace(" fails", " -> int fails"));

    let program = "def counted(items: list[int]):\n    len(items)\n";
    let help = "write it after the parameters: `def counted(items: list[int]) -> int:`, or drop what its last line gives with `_ = ` before it";
    assert_eq!(helps_as_written(program), [help]);

    let said = "the last line of `main` gives back a value that nothing uses @ len([1])";
    for block in [
        "len([1])",
        "shared n = 1\n    lock n:\n        len([1])",
        "match 1:\n        case 1: len([1])\n        case _:\n            len([1])",
    ] {
        let program = format!("def main():\n    {block}\n");
        assert_eq!(problems_as_written(&program), [said], "{block}");
        let fixed = fixed(&program);
        assert_eq!(fixed, program.replace("len(", "_ = len("));
        assert_eq!(problems_as_written(&fixed), Vec::<String>::new(), "{fixed}");
    }
    // An `except` block's last line is its call's value, and the call's line gets the one `_ = `.
    let risky = "def risky(n: int) -> int fails InvalidValue:\n    if n > 1:\n        fail InvalidValue(\"many\")\n    return n\n\n";
    let program = format!(
        "{risky}def main():\n    risky(1) except why:\n        assert why is InvalidValue\n        0\n"
    );
    assert_eq!(fixed(&program), program.replace("    risky(1)", "    _ = risky(1)"));
}

/// The help on each problem of a program exactly as it's written.
fn helps_as_written(source: &str) -> Vec<String> {
    let Ok(module) = fennec_syntax::parse(source) else { return vec!["parse error".to_owned()] };
    let found = fennec_check::check(&module).err().unwrap_or_default();
    found.into_iter().map(|problem| problem.help.unwrap_or_default()).collect()
}
