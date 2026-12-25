//! Optionals: a `T?` can't be used as a `T` until it's known not to be None, by an `is None`
//! check or `else`. `match` over an enum covers every case.

use crate::{helps, problems};

const FIND: &str = "
struct Weapon:
    damage: int

struct Player:
    name: str
    weapon: Weapon? = None

def find(name: str) -> Player?:
    if name == '':
        return None
    return Player(name=name)
";

fn with_find(body: &str) -> Vec<String> {
    crate::in_main_after(FIND, body)
}

#[test]
fn optionals_are_checked_before_use() {
    let program = "
        player = find('a')
        stdout.print(player.name, player.weapon, find('b').name.upper(), player + 1, -player)
        for n in find('c'):
            pass
        if player:
            pass
        nothing = None
        stdout.print(nothing.name, nothing[0])
    ";
    assert_eq!(
        with_find(program),
        [
            "this might be None @ player.name",
            "this might be None @ player.weapon",
            "this might be None @ find(\"b\").name",
            "this might be None @ player",
            "this might be None @ player",
            "this might be None @ find('c')".replace('\'', "\"").as_str(),
            "`if` needs a bool, but this is a Player? @ player",
            "this might be None @ nothing.name",
            "this might be None @ nothing",
        ]
    );
    let help = helps(&format!("{FIND}\ndef f():\n    find('a').name\n"));
    assert_eq!(help, ["end it with `else` and a default, as `find(\"a\").name else \"\"`"]);
}

/// The change a missing field is given covers that field and nothing after it: with no brackets,
/// `find("a").name else "" + "x"` passed the check and lost the "x".
#[test]
fn a_default_for_a_missing_field_goes_in_brackets_where_more_follows() {
    let changed = |line: &str| {
        let source = format!("{}\ndef f(ready: bool):\n    _ = {line}\n", crate::dedent(FIND));
        let module = fennec_syntax::parse(&source).unwrap();
        let mut problems = fennec_check::check(&module).unwrap_err();
        assert_eq!(problems.len(), 1, "{line}: {problems:?}");
        let mut edits = problems.remove(0).hint.unwrap().edits;
        edits.sort_by_key(|edit| std::cmp::Reverse(edit.span.start));
        let mut text = source;
        for edit in edits {
            text.replace_range(edit.span.start as usize..edit.span.end as usize, &edit.text);
        }
        let again = fennec_syntax::parse(&text).unwrap();
        assert!(fennec_check::check(&again).is_ok(), "{text}");
        text.trim_end().rsplit_once("_ = ").unwrap().1.to_owned()
    };
    for (written, wanted) in [
        ("find(\"a\").name", "find(\"a\").name else \"\""),
        ("[find(\"a\").name, \"b\"]", "[find(\"a\").name else \"\", \"b\"]"),
        ("len(find(\"a\").name)", "len(find(\"a\").name else \"\")"),
        ("find(\"a\").name + \"x\"", "(find(\"a\").name else \"\") + \"x\""),
        ("\"x\" + find(\"a\").name", "\"x\" + (find(\"a\").name else \"\")"),
        ("find(\"a\").name.upper() + \"x\"", "(find(\"a\").name else \"\").upper() + \"x\""),
        ("find(\"a\").name if ready else \"b\"", "(find(\"a\").name else \"\") if ready else \"b\""),
        ("[ch for ch in find(\"a\").name if ready]", "[ch for ch in (find(\"a\").name else \"\") if ready]"),
    ] {
        assert_eq!(changed(written), wanted);
    }
}

#[test]
fn leaving_early_when_none_narrows_the_rest() {
    let program = "
        def a(name: str):
            player = find(name)
            if player is None:
                return
            _ = player.name

        def b(names: list[str]):
            for name in names:
                player = find(name)
                if player is None:
                    continue
                _ = player.name
            for name in names:
                player = find(name)
                if player is None:
                    break
                _ = player.name

        error Missing:
            name: str

        def c(name: str):
            player = find(name)
            if not (player is not None):
                fail Missing(name)
            _ = player.name

        def d(name: str):
            player = find(name)
            if player is None:
                stdout_less = 1
            _ = player.name
    ";
    assert_eq!(
        problems(&format!("{FIND}\n{}", crate::dedent(program))),
        ["this might be None @ player.name"]
    );
}

#[test]
fn checks_narrow_the_code_they_guard() {
    let program = "
        def a(name: str):
            player = find(name)
            if player is not None:
                stdout_less = player.name
            if player is not None and player.weapon is not None:
                stdout_less = player.weapon.damage
            if player is None or player.name == '':
                stdout_less = 1
            label = player.name if player is not None else '?'
            other = '?' if player is None else player.name
            while player is not None:
                stdout_less = player.name
            if player is None:
                pass
            elif player.name == '':
                pass
            else:
                stdout_less = player.name
            names = [p.name for p in [player] if p is not None]
            _ = player.name
    ";
    assert_eq!(
        problems(&format!("{FIND}\n{}", crate::dedent(program))),
        ["this might be None @ player.name"]
    );
}

#[test]
fn narrowing_ends_with_the_code_it_guards() {
    let program = "
        def a(name: str):
            player = find(name)
            if player is not None:
                pass
            stdout_less = player.name
            ok = player is not None and True
            again = player.name
            either = player.name if True else ''
    ";
    assert_eq!(
        problems(&format!("{FIND}\n{}", crate::dedent(program))),
        [
            "this might be None @ player.name",
            "this might be None @ player.name",
            "this might be None @ player.name",
        ]
    );
}

#[test]
fn question_mark_and_else_chains() {
    let program = "
        def b(name: str):
            damage = find(name).weapon.damage else 0
            damage + 1

        def c(name: str):
            name_length = (find(name).name else '').len()

        def d(name: str):
            player = find(name) else Player(name='x')
            _ = player.name.upper()
            find(name).name.upper()

        def e(name: str):
            player = find(name)?
            _ = player.name

        def f(name: str):
            longer = find(name).name.len() + 1 else 0
    ";
    assert_eq!(
        problems(&format!("{FIND}\n{}", crate::dedent(program))),
        [
            "this might be None @ find(name).name",
            "`?` needs a result, but this is a Player? @ find(name)",
            "this might be None @ find(name).name",
        ]
    );
}

#[test]
fn assigning_a_value_counts_as_checking() {
    let program = "
        def a(name: str):
            mut player = find(name)
            if player is None:
                player = Player(name='x')
            _ = player.name

        def b(names: list[str]):
            mut best = find('')
            for name in names:
                if best is None or len(name) > len(best.name):
                    best = Player(name=name)
            best.name

        def c(names: list[str]):
            mut last = find('a')
            last = Player(name='y')
            _ = last.name
            last = None
            _ = last.name
    ";
    assert_eq!(
        problems(&format!("{FIND}\n{}", crate::dedent(program))),
        ["this might be None @ best.name", "this might be None @ last.name",]
    );
}

#[test]
fn match_over_an_enum_covers_every_case() {
    let program = "
        enum Light:
            Red
            Green
            Blue(level: int)

        def a(light: Light):
            match light:
                case .Red: 1
                case .Green: 2
                case .Blue(level): level

        def b(light: Light):
            match light:
                case .Red: 1

        def c(light: Light):
            match light:
                case .Blue(3): 1
                case .Red: 2
                case _: 3

        def d(light: Light):
            match light:
                case other: 1

        def e(light: Light):
            match light:
                case .Blue(3): 1
                case .Red: 2
                case .Green: 3

        def f(light: Light):
            match light:
                case .Purple: 1
                case .Red: 2
                case _: 3
    ";
    assert_eq!(
        problems(program),
        [
            "this `match` doesn't handle `Light.Green` or `Light.Blue` @ light",
            "this `match` doesn't handle `Light.Blue` @ light",
            "`Light` has no case called `Purple` @ case .Purple:",
        ]
    );
    let help = helps("enum L:\n    A\n    B\n    C\n\ndef f(l: L):\n    match l:\n        case .A: 1\n");
    assert_eq!(help, ["add `case .B:` and `case .C:`, or `case _:` for everything else"]);
}

#[test]
fn match_binds_the_fields_of_each_case() {
    let program = "
        enum Shape:
            Circle(radius: float)
            Pair(sides: (int, str))

        error Missing:
            name: str

        def area(shape: Shape):
            match shape:
                case .Circle(radius): radius + 1.0
                case .Pair((count, label)): label + count

        def name(shape: Shape):
            match shape:
                case .Circle(radius, extra): 1
                case _: 2

        def other(n: int):
            match n:
                case 1: 'one'
                case (a, b): a
                case Circle(r): r + 1
                case Missing(name): name + 1
                case value: value + 1.5
    ";
    assert_eq!(
        problems(program),
        [
            "can't use `+` on a str and an int @ label + count",
            "this pattern has 2 parts, but the value has 1 fields @ case .Circle(radius, extra):",
            "this pattern is a tuple, but the value is an int @ case (a, b):",
            "this case can't match: the value is an int, never `Circle` @ case Circle(r):",
            "this case can't match: the value is an int, never `Missing` @ case Missing(name):",
            "can't use `+` on a str and an int @ name + 1",
            "can't mix int and float in `+` @ value + 1.5",
        ]
    );
}

/// A pattern can name the fields it matches, in any order and leaving any out: each name gets
/// its field's type. Another kit's type is matched that way only, so a field added to it with a
/// default never breaks a `match`. A kit's own types still match by position.
#[test]
fn a_pattern_names_the_fields_it_matches() {
    let fields = |source: &str| -> Vec<String> {
        problems(source)
            .iter()
            .map(|problem| problem.split(" @ ").next().unwrap_or_default().to_owned())
            .collect()
    };
    let program = "
struct Point:
    x: int
    y: str

enum Shape:
    Circle(radius: float)
    Rect(width: float, height: int)

def area(shape: Shape) -> float:
    match shape:
        case .Rect(height=h, width=w): return w * h
        case .Circle(radius=r): return r * r

def label(point: Point) -> str:
    match point:
        case Point(y=name): return name
        case Point(x, y): return y

def checked(text: str) -> str fails InvalidValue:
    fail InvalidValue(reason=text)

def read() -> str:
    text = checked(\"a\") except why:
        case InvalidValue(reason=why):
            return why
    return text
";
    assert_eq!(fields(program), ["can't mix int and float in `*`"]);
    let unknown = "
struct Point:
    x: int

def f(point: Point) -> int:
    match point:
        case Point(z=a): return a
";
    assert_eq!(fields(unknown), ["`Point` has no field `z`: it has `x`"]);
    let positional = "
def checked(text: str) -> str fails InvalidValue:
    fail InvalidValue(reason=text)

def read() -> str:
    text = checked(\"a\") except why:
        case InvalidValue(why):
            return why
    return text
";
    assert_eq!(
        fields(positional),
        ["`InvalidValue` comes from another kit, so this pattern names the fields it reads"]
    );
    assert_eq!(
        helps(positional),
        [
            "write `InvalidValue(reason=...)`, or `InvalidValue()` to read none, and a field added to it never breaks this; `fennec fix` adds the names"
        ]
    );
    let none_read = "
def checked(text: str) -> str fails InvalidValue:
    fail InvalidValue(reason=text)

def read() -> str:
    text = checked(\"a\") except why:
        case InvalidValue():
            return \"failed\"
    return text
";
    assert_eq!(fields(none_read), Vec::<String>::new());
}

#[test]
fn match_arms_make_a_value() {
    let program = "
        enum Light:
            Red
            Green

        def label(light: Light):
            text = match light:
                case .Red: 'stop'
                case .Green:
                    if True:
                        'go'
                    else:
                        'maybe'
            text + 1
    ";
    assert_eq!(problems(program), ["can't use `+` on a str and an int @ text + 1"]);
}

#[test]
fn or_conditions_narrow_when_they_are_false() {
    let program = "
        def a(x: str, y: str):
            first = find(x)
            second = find(y)
            if first is None or second is None:
                first.name
                return
            _ = first.name + second.name
    ";
    assert_eq!(problems(&format!("{FIND}\n{}", crate::dedent(program))), ["this might be None @ first.name"]);
}

#[test]
fn checked_fields_are_forgotten_when_their_value_changes() {
    let program = "
        def a(name: str):
            mut player = Player(name=name)
            if player.weapon is not None:
                stdout_less = player.weapon.damage
                player = Player(name='other')
                again = player.weapon.damage
            if player.weapon is not None:
                player.weapon = None
                more = player.weapon.damage
            if player.weapon is None:
                player.weapon = Weapon(damage=2)
                given = player.weapon.damage

        def b(ghost_free: int):
            if ghost is None:
                pass
    ";
    assert_eq!(
        problems(&format!("{FIND}\n{}", crate::dedent(program))),
        [
            "this might be None @ player.weapon.damage",
            "this might be None @ player.weapon.damage",
            "this might be None @ player.weapon.damage",
            "`ghost` doesn't exist @ ghost",
        ]
    );
}

/// A field path checked for `None` stays checked until something could change it (#2267). A
/// change inside it, or to a field beside it, leaves it checked, nested or a `for ref` item's. An
/// assignment to it or to what holds it, a `ref` call given what holds it, and a method taking
/// `ref self` on what holds it each forget it, and reading it as checked after says where it
/// might have changed.
#[test]
fn a_checked_field_path_stays_checked_until_something_could_change_it() {
    let program = "
        struct Holder:
            weapon: Weapon?
            name: str

            def disarm(ref self):
                self.weapon = None

        struct Camp:
            holder: Holder

        def disarmed(ref holder: Holder):
            holder.weapon = None

        def kept(name: str) -> int:
            mut holder = Holder(weapon=Weapon(damage=1), name=name)
            mut total = 0
            if holder.weapon is not None:
                holder.weapon.damage += 1
                holder.name = 'renamed'
                total += holder.weapon.damage
            mut camp = Camp(holder=holder)
            if camp.holder.weapon is not None:
                camp.holder.weapon.damage += 2
                camp.holder.name = 'camp'
                total += camp.holder.weapon.damage
            mut holders = [holder]
            for ref each in holders:
                if each.weapon is not None:
                    each.weapon.damage += 3
                    total += each.weapon.damage
            return total

        def forgotten(name: str) -> int:
            mut holder = Holder(weapon=Weapon(damage=1), name=name)
            mut total = 0
            if holder.weapon is not None:
                disarmed(ref holder)
                total += holder.weapon.damage
            if holder.weapon is not None:
                holder.disarm()
                total += holder.weapon.damage
            if holder.weapon is not None:
                holder.weapon = None
                total += holder.weapon.damage
            mut camp = Camp(holder=holder)
            if camp.holder.weapon is not None:
                camp.holder = Holder(weapon=None, name='new')
                total += camp.holder.weapon.damage
            return total
    ";
    let program = format!("{FIND}\n{}", crate::dedent(program));
    assert_eq!(
        problems(&program),
        [
            "this might be None @ holder.weapon.damage",
            "this might be None @ holder.weapon.damage",
            "this might be None @ holder.weapon.damage",
            "this might be None @ camp.holder.weapon.damage",
        ]
    );
    let said = helps(&program);
    assert_eq!(said.len(), 4, "{said:?}");
    assert!(
        said.iter().all(|help| help
            .contains("was checked for `None`, but the line the note points at might have changed it")),
        "{said:?}"
    );
}

#[test]
fn match_cases_bind_typed_values() {
    let program = "
        enum Shape:
            Circle(radius: float)

        error Oops:
            why: str

        def risky(n: int):
            if n > 1:
                fail Oops('x')
            n

        def a(n: int):
            value = risky(n) except error:
                error + 1
            value + 'a'

        def b(shape: Shape, other: T):
            match shape:
                case .Circle(r): r + int(1)
            _ = match other:
                case .Circle(dotted): dotted + int(1)
                case Circle(plain): plain + 1
                case _: 0
            _ = match 3:
                case .Circle(number): number + 1
                case _: 0
            pair = (1, 'a')
            match pair:
                case (a, b, c): c
                case _: 0
    ";
    assert_eq!(
        problems(program),
        [
            "can't use `+` on an Oops and an int @ error + 1",
            "can't use `+` on an int and a str @ value + \"a\"",
            "`T` isn't a type @ T",
            "can't mix int and float in `+` @ r + int(1)",
            "can't mix int and float in `+` @ dotted + int(1)",
            "this case can't match: an int has no cases, so it's never `.Circle` @ case .Circle(number):",
            "this pattern has 3 parts, but the value has 2, so it can't match @ case (a, b, c):",
        ]
    );
}

#[test]
fn a_list_written_where_a_list_of_optionals_goes_is_one() {
    let program = "
        def f() -> int:
            mut numbers: list[int?] = [1, 2]
            numbers.append(None)
            return numbers[0] + 1
    ";
    assert_eq!(problems(program).len(), 1, "{:?}", problems(program));
    assert!(problems(program)[0].contains("numbers[0]"), "{:?}", problems(program));
}

/// A list declared to hold optionals holds them when it's given a comprehension making plain
/// items: it can still be given `None`, by `append` or by setting an item, and an item read
/// from it might be `None`. The same holds for a list declared optional itself.
#[test]
fn a_comprehension_given_where_optionals_go_keeps_the_declared_items() {
    let program = "
        def f(base: list[int]) -> int:
            mut rows: list[list[int]?] = [base for at in range(3)]
            rows.append(None)
            rows[0] = None
            mut maybe: list[int?]? = [at for at in range(2)]
            maybe.append(None)
            return rows[1].len()
    ";
    assert_eq!(problems(program), ["this might be None @ rows[1]"]);
}

/// An optional of an optional, as a generic's `T?` of an `int?`, stays apart from `int?` (#2413):
/// `else` takes off one of them, and an `int?` given where one goes is the one inside.
#[test]
fn an_optional_of_an_optional_stays_apart_from_the_optional() {
    let program = "def peeled[T](held: T?, fallback: T) -> T:\n    return held else fallback\n\n\
                   def wrapped[T](held: T) -> T?:\n    return held\n\n\
                   def main(stdout: Stdout):\n    inner: int? = None\n    \
                   stdout.print(peeled(wrapped(inner), fallback=5))\n";
    assert_eq!(problems(program), Vec::<String>::new());
    let flat = "def flat(ref held: list[int?]) -> int:\n    return held.pop() else 5\n";
    assert_eq!(problems(flat), ["this might be None @ held.pop() else 5"]);
}

/// A `T??` written by hand is a compile error that shows an enum, wherever a type is written: a
/// parameter's, a return's, a field's, a case's, an alias's, a local's and a nested function's.
/// One that forms through generics, as `pop()` on a `list[int?]`, is fine.
#[test]
fn an_optional_of_an_optional_cant_be_written() {
    let program = "type Seen = int?\n\nstruct Cache:\n    held: int??\n\n\
                   enum Reading:\n    Read(value: list[str??])\n    Unread\n\n\
                   def f(held: int??, seen: Seen?) -> int???:\n    \
                   local: int?? = None\n    \
                   def inner() -> bool??:\n        return None\n    \
                   _ = inner()\n    return local\n\n\
                   def main(stdout: Stdout):\n    numbers: list[int?] = [1, None]\n    \
                   stdout.print(numbers.pop())\n";
    let refused = |written: &str| {
        format!(
            "`{written}` is an optional of an optional, which can't be written: its two kinds of nothing \
             would be told apart only by how many `?` there are @ {written}"
        )
    };
    assert_eq!(
        problems(program),
        [
            refused("int??"),
            refused("str??"),
            refused("int??"),
            refused("Seen?"),
            refused("int???"),
            refused("int??"),
            refused("bool??"),
        ]
    );
    assert_eq!(
        helps("def f(held: int??) -> int:\n    return 0\n"),
        ["write an enum that names each kind of nothing, like `enum Reading:` with the cases `Unread`, \
          `Blank` and `Read(value: int)`, in place of an `int??` whose outer `None` is unread and inner \
          `None` blank"]
    );
}

#[test]
fn what_a_mut_parameter_can_make_none_is_checked_again() {
    let program = "
        def cleared(ref value: int?):
            value = None

        def f(n: int?) -> int:
            mut held = n
            if held is not None:
                cleared(ref held)
                return held + 1
            return 0
    ";
    assert_eq!(problems(program), ["this might be None @ held"]);
    let keeps_what_it_knows = "
        def bumped(ref value: int):
            value += 1

        def f(n: int?) -> int:
            mut held = n
            if held is not None:
                bumped(ref held)
                return held + 1
            return 0
    ";
    assert_eq!(problems(keeps_what_it_knows), Vec::<String>::new());
}

/// A type parameter two names are given to is all both were declared as, when what each holds now
/// differs (#2873). Each holds any of that again after the call, and what the function gives back
/// is it too. One no other argument stretches is still what it's known to hold, so `n + 1` is fine
/// before and after.
#[test]
fn a_generic_ref_is_all_its_place_was_declared_when_another_argument_needs_it() {
    let program = "
        struct Crate:
            side: int

        struct Holder:
            size: int?

        def trade[T](ref first: T, ref second: T):
            kept = first
            first = second
            second = kept

        def replaced[T](ref slot: T, value: T) -> T:
            old = slot
            slot = value
            return old

        def fine():
            mut shape: Crate | str = Crate(side=1)
            mut text: Crate | str = \"text\"
            trade(ref shape, ref text)
            mut n: int? = 5
            if n is not None:
                old = replaced(ref n, value=6)
                _ = old + n

        def refused(holder: Holder):
            mut shape: Crate | str = Crate(side=1)
            old = replaced(ref shape, value=\"text\")
            _ = old.side
            shape = Crate(side=2)
            _ = replaced(ref shape, value=\"text\")
            _ = shape.side
            mut n: int? = 5
            _ = replaced(ref n, value=None)
            _ = n + 1
            mut held = holder
            if held.size is not None:
                _ = replaced(ref held.size, value=None)
                _ = held.size + 1
            mut crate = Crate(side=3)
            _ = replaced(ref crate, value=\"text\")
            _ = replaced(ref shape, value=7)
    ";
    assert_eq!(
        problems(program),
        [
            "a Crate | str has no field `side` @ old.side",
            "a Crate | str has no field `side` @ shape.side",
            "this might be None @ n",
            "this might be None @ held.size",
            "`value` should be a Crate, but this is a str @ \"text\"",
            "`value` should be a Crate | str, but this is an int @ 7",
        ]
    );
}

/// What's passed with `ref` has to hold all its parameter does, since the function can put in
/// anything the parameter holds (#2596): a `list[int]` where a `list[int?]` is changed, a `Crate`
/// where a `Crate | Heap` is, and a field or an item that holds less. One declared as the whole
/// type and narrowed where it's passed, the same type, and a generic's are all fine.
#[test]
fn a_ref_argument_has_to_hold_all_its_parameter_does() {
    let program = "
        struct Crate:
            items: list[int]

        struct Heap:
            held: int

        def add_missing(ref items: list[int?]):
            items.append(None)

        def swapped(ref shape: Crate | Heap):
            shape = Heap(held=1)

        def pushed[T](ref items: list[T], item: T):
            items.append(item)

        def refused(made: Crate):
            mut numbers = [1, 2]
            add_missing(ref numbers)
            mut crate = made
            swapped(ref crate)
            add_missing(ref crate.items)
            mut lists = [[1]]
            add_missing(ref lists[0])

        def fine(made: Crate | Heap, given: int?):
            mut maybe: list[int?] = [1]
            add_missing(ref maybe)
            mut shape = made
            if shape is Crate:
                swapped(ref shape)
            mut numbers = [1]
            pushed(ref numbers, 2)
    ";
    let list =
        "`add_missing` changes `items`, a list[int?], so it could put in what this, a list[int], can't hold";
    assert_eq!(
        problems(program),
        [
            format!("{list} @ numbers"),
            "`swapped` changes `shape`, a Crate | Heap, so it could put in what this, a Crate, can't hold @ crate"
                .to_owned(),
            format!("{list} @ crate.items"),
            format!("{list} @ lists[0]"),
        ]
    );
}

/// A generic type's arguments are exact, since a `shared` value or a channel's end is one value
/// written and read through every name for it. A `shared list[int]` given where a
/// `shared list[int?]` goes could be given a `None`, and a `Sender[int]` where a `Sender[int?]`
/// goes could send one, which the other end reads as an int. So is an `Inbox[int]` read as an
/// `Inbox[int | str]`, whose items are laid out otherwise. Before, the checker let them all through,
/// and each stopped later: an internal error or "isn't lowered yet". Each way in is refused: a
/// call, a struct's field, a generic struct's, what's given back.
#[test]
fn a_generic_types_arguments_are_exactly_whats_wanted() {
    let program = "
        from std.concurrent import Inbox, Sender, channel

        struct Feed:
            out: Sender[int?]

        struct Pool[T]:
            out: Sender[T]

        def add_missing(numbers: shared list[int?]):
            lock numbers as ref held:
                held.append(None)
            return

        def send_missing(out: Sender[int?]) -> str:
            out.send(None) except why:
                return f\"{why}\"
            return \"sent\"

        def fed(feed: Feed) -> int:
            return 1

        def pooled(pool: Pool[int?]) -> int:
            return 1

        def widened(numbers: shared list[int]) -> shared list[int?]:
            return numbers

        def first_of(inbox: Inbox[int | str]) -> int:
            return 1

        def sent_exactly[T](out: Sender[T]) -> int:
            return 1

        def main(stdout: Stdout):
            shared numbers = [1, 2]
            add_missing(numbers)
            with channel[int](4) as ints:
                said = send_missing(ints.sender())
                fine = sent_exactly(ints.sender())
                stdout.print(said, fine, fed(Feed(out=ints.sender())), pooled(Pool(out=ints.sender())))
                stdout.print(first_of(ints.inbox()))
            with channel[int?](4) as maybe:
                stdout.print(send_missing(maybe.sender()), pooled(Pool(out=maybe.sender())))
            return
    ";
    let sender = "`out` should be a Sender[int?], but this is a Sender[int] @ ints.sender()";
    assert_eq!(
        problems(program),
        [
            "`widened` returns a shared list[int?], but this is a shared list[int] @ numbers",
            "`numbers` should be a shared list[int?], but this is a shared list[int] @ numbers",
            sender,
            sender,
            sender,
            "`inbox` should be an Inbox[int | str], but this is an Inbox[int] @ ints.inbox()",
        ]
    );
    // Every other generic in std that holds a runtime's handle: a channel itself, a pool and what's
    // borrowed from one.
    let others = "
        from std.concurrent import Borrowed, Channel, Pool, channel

        struct Crate:
            size: int

        struct Heap:
            weight: int

        def channel_of(numbers: Channel[int?]) -> int:
            return 1

        def pool_of(pool: Pool[Crate | Heap]) -> int:
            return 1

        def borrowed_of(lent: Borrowed[Crate | Heap]) -> int:
            return 1

        def given(pool: Pool[Crate], lent: Borrowed[Crate]) -> int:
            return pool_of(pool) + borrowed_of(lent)

        def main(stdout: Stdout):
            with channel[int](4) as numbers:
                stdout.print(channel_of(numbers))
            return
    ";
    assert_eq!(
        problems(others),
        [
            "`pool` should be a Pool[Crate | Heap], but this is a Pool[Crate] @ pool",
            "`lent` should be a Borrowed[Crate | Heap], but this is a Borrowed[Crate] @ lent",
            "`numbers` should be a Channel[int?], but this is a Channel[int] @ numbers",
        ]
    );
}

/// A union known to hold one member, given by `ref` where the whole union is taken, can come back
/// holding another, so it's known as the union again, however it was narrowed: by `is`, by what
/// it was given, by what's left after one member leaves, in a `match` case or as a `for ref`
/// loop's item. Given where its own member is taken, it can only come back as that member.
#[test]
fn what_a_ref_parameter_can_make_another_member_is_checked_again() {
    let shapes = "
        struct Crate:
            items: list[int]

        struct Heap:
            held: int

        def swapped(ref shape: Crate | Heap):
            if shape is Crate:
                shape = Heap(held=len(shape.items))

        def grown(ref crate: Crate):
            crate.items.append(1)
    ";
    let after = |body: &str| {
        problems(&format!(
            "{shapes}\n        def f(made: Crate | Heap, shapes: list[Crate | Heap]) -> int:\n{body}"
        ))
    };
    let narrowed = [
        "            mut shape = made\n            if shape is Crate:\n                swapped(ref shape)\n                return len(shape.items)\n            return 0\n",
        "            mut shape: Crate | Heap = Crate(items=[2])\n            swapped(ref shape)\n            return len(shape.items)\n",
        "            mut shape = made\n            if shape is Heap:\n                return 0\n            swapped(ref shape)\n            return len(shape.items)\n",
        "            mut shape = made\n            match shape:\n                case Crate(items=_):\n                    swapped(ref shape)\n                    return len(shape.items)\n                case Heap(held=_):\n                    return 0\n",
        "            mut shapes_here = shapes\n            for ref shape in shapes_here:\n                if shape is Crate:\n                    swapped(ref shape)\n                    return len(shape.items)\n            return 0\n",
    ];
    for body in narrowed {
        assert_eq!(after(body), ["a Crate | Heap has no field `items` @ shape.items"], "{body}");
    }
    let keeps_what_it_knows = "            mut shape = made\n            if shape is Crate:\n                grown(ref shape)\n                return len(shape.items)\n            return 0\n";
    assert_eq!(after(keeps_what_it_knows), Vec::<String>::new());
    let program = format!("{shapes}\n        def f(made: Crate | Heap) -> int:\n{}", narrowed[0]);
    assert_eq!(
        helps(&program),
        [
            "only `Crate` has `.items`: read it where it's known to be one, after an `is` check or in a `match` case for it"
        ]
    );
}

#[test]
fn a_loop_sees_what_its_body_changes() {
    let cases = [
        ("mut x: int? = 5\nfor n in names:\n    use(x + 1)\n    x = None\n", "x"),
        ("mut x: int? = 5\nmut more = True\nwhile x + 1 > 0 and more:\n    x = None\n", "x"),
        ("mut x: int? = 5\nfor n in names:\n    for m in names:\n        use(x + 1)\n    x = None\n", "x"),
        ("mut x: int? = 5\nfor n in names:\n    for m in names:\n        x = None\n    use(x + 1)\n", "x"),
        ("mut x: int? = 5\nfor n in names:\n    use(x + 1)\n    if n == 'a':\n        x = None\n", "x"),
        ("mut x: int? = 5\nfor n in names:\n    use(x + 1)\n    x = None\n    continue\n", "x"),
        ("mut x: int? = 5\nfor n in names:\n    use(x + 1)\n    x = None\n    break\n", "x"),
        (
            "mut x: int? = 5\nfor n in names:\n    x = None\n    if n == 'a':\n        break\n    x = 1\nuse(x + 1)\n",
            "x",
        ),
        (
            "mut x: int? = 5\nfor n in names:\n    match n:\n        case 'a':\n            use(x + 1)\n        case _:\n            x = None\n",
            "x",
        ),
        ("mut x: int? = 5\nfor n in names:\n    use(x + 1)\n    clear(ref x)\n", "x"),
        // It never holds None, but the loop's first look at it doesn't know that.
        ("mut x: int? = 5\nfor n in names:\n    x = x + 1\n", "x"),
        (
            "mut h = Held(x=1)\nif h.x is not None:\n    for n in names:\n        use(h.x + 1)\n        h.x = None\n",
            "h.x",
        ),
        (
            "mut h = Held(x=1)\nif h.x is not None:\n    for n in names:\n        use(h.x + 1)\n        h.clear()\n",
            "h.x",
        ),
    ];
    for (body, read) in cases {
        let found = problems(&in_a_loop_function(body));
        assert_eq!(found, [format!("this might be None @ {read}")], "{body}");
    }
}

#[test]
fn a_loop_keeps_what_its_body_leaves_alone() {
    let cases = [
        "x: int? = 5\nif x is None:\n    return\nfor n in names:\n    use(x + 1)\n",
        "mut x: int? = 5\nif x is None:\n    return\nfor n in names:\n    use(x + 1)\nx = None\nuse(x else 0)\n",
        "mut x: int? = None\nfor n in names:\n    x = 1\n    use(x + 1)\n",
        "mut x: int? = None\nfor n in names:\n    if x is not None:\n        use(x + 1)\n    x = 1\n",
        "h = Held(x=1)\nif h.x is not None:\n    for n in names:\n        use(h.x + 1)\n        _ = h.show()\n",
    ];
    for body in cases {
        assert_eq!(problems(&in_a_loop_function(body)), Vec::<String>::new(), "{body}");
    }
}

fn in_a_loop_function(body: &str) -> String {
    let body = format!("    {}", body.trim_end().replace('\n', "\n    "));
    format!(
        "struct Held:
    x: int?

    def clear(ref self):
        self.x = None

    def show(self) -> int:
        1

def use(n: int):
    pass

def clear(ref slot: int?):
    slot = None

def run(names: list[str]):
{body}
"
    )
}

/// A chain ending in `else` that goes through a call that can fail is refused at the call:
/// `else` is for a missing value, and a failure is handled with `except` on a line of its own.
/// `.expect(...)` reads the value, and the line the refusal shows checks.
#[test]
fn an_else_chain_through_a_failing_step_is_refused() {
    let empty: [&str; 0] = [];
    let types = "error Lost:\n    why: str\n\nstruct Part:\n    name = \"\"\n\n    def again(self) -> Part fails Lost:\n        return self\n\ndef find(n: int) -> Part fails Lost:\n    if n > 1: fail Lost(why=\"big\")\n    return Part()\n";
    let kept = |body: &str| crate::in_main_after(types, &format!("{body}\nstdout.print(1)\n"));
    let refused = |at: &str| {
        format!(
            "this can fail, and `else` doesn't handle a failure: `else` is for a value that's missing @ {at}"
        )
    };
    for body in ["name: str = find(1).name else \"?\"", "size: int = len(find(1).name else \"\")"] {
        assert_eq!(kept(body), [refused("find(1)")], "{body}");
    }
    // Each call in the chain that can fail is named.
    for body in ["name: str = find(1).again().name else \"?\"", "part: Part = find(1).again() else Part()"] {
        assert_eq!(kept(body), [refused("find(1)"), refused("find(1).again()")], "{body}");
    }
    for body in [
        "kept: str = find(1).expect(\"there\").name\nstdout.print(kept)",
        "found = find(1) except Lost(): None\nname: str = found.name else \"?\"\nstdout.print(name)",
    ] {
        assert_eq!(kept(body), empty, "{body}");
    }
    let said = kept("stdout.print(find(1).name)");
    assert_eq!(said, ["this is the result of something that can fail @ find(1).name"]);
}

/// An error about a `case` points at the `case`, up to its `:`, and not at a body on the same line.
#[test]
fn an_error_about_a_case_leaves_out_the_body_beside_it() {
    let program = "def f(pair: (int, int)) -> int:\n    match pair:\n        case (a, b, c): return a\n        case _: return 0\n";
    assert_eq!(
        problems(program),
        ["this pattern has 3 parts, but the value has 2, so it can't match @ case (a, b, c):"]
    );
    // The one case of an `except` has nothing before its body to point at but the `:`.
    let program = "error Bad:\n    Empty\n    Long(size: int)\n\n\
        def load() -> int fails Bad:\n    fail .Empty\n\n\
        def f() -> int:\n    return load() except Bad(): 0\n";
    assert_eq!(problems(program), ["`Bad()` takes every case of `Bad`, which drops them all @ : 0\n"]);
}

/// What an `else:` or `except why:` block sets holds after it only when the block goes on. One that
/// set a name and left had the name read after it as what was set, so an `int?` that was `None`
/// was read as an `int`, and gave 0; one that went on had the name's value from before forgotten.
#[test]
fn what_an_else_block_sets_holds_after_it_only_where_it_goes_on() {
    let types = "error Lost:\n    why: str\n\ndef small(n: int) -> int?:\n    return n if n < 3 else None\n\ndef find(n: int) -> int fails Lost:\n    if n > 1: fail Lost(why=\"big\")\n    return n\n";
    let found = |body: &str| crate::in_main_after(types, body);
    let empty: [&str; 0] = [];
    for head in ["kept = small(1) else:\n", "kept = find(1) except why:\n    stdout.print(why.why)\n"] {
        let after = |before: &str, block: &str, read: &str| {
            found(&format!("mut held: int? = {before}\n{head}{block}stdout.print(kept, {read})\n"))
        };
        let left = "    held = 3\n    stdout.print(held + 1)\n    return\n";
        assert_eq!(after("None", left, "held"), empty, "{head}");
        assert_eq!(after("None", left, "held + 1").len(), 1, "{head}");
        assert_eq!(after("4", left, "held + 1"), empty, "{head}");
        let went_on = "    stdout.print(held)\n    held = None\n    5\n";
        assert_eq!(after("4", went_on, "held"), empty, "{head}");
        assert_eq!(after("4", went_on, "held + 1").len(), 1, "{head}");
        assert_eq!(
            after("None", "    stdout.print(held)\n    held = 6\n    5\n", "held + 1").len(),
            1,
            "{head}"
        );
    }
}

/// A case over an optional is one of what it can hold, so its fields have their types and a
/// misspelled one is found.
#[test]
fn a_case_over_an_optional_binds_its_fields() {
    let program = "
        enum Content:
            Text(text: str)
            Blank

        def shown(content: Content?) -> str:
            match content:
                case .Text(text): return text + 1
                case .Txt(_): return 'c'
                case _: return ''
    ";
    assert_eq!(
        problems(program),
        [
            "can't use `+` on a str and an int @ text + 1",
            "`Content` has no case called `Txt` @ case .Txt(_):"
        ]
    );
}

/// A case of something the value never is would build no code, so it's refused, whatever the
/// value is.
#[test]
fn a_case_that_cant_match_is_refused() {
    let program = "
        struct Point:
            x: int

        struct Other:
            x: int

        enum Kind:
            Late(by: int)
            Off

        error Gone:
            why: str

        def over(n: int, items: list[int], point: Point, kind: Kind, mixed: Kind | int, pair: (int, Point)):
            _ = match n:
                case .Off: 1
                case Point(_): 2
                case _: 3
            _ = match items:
                case .Late(_): 4
                case _: 5
            _ = match point:
                case Other(_): 6
                case Point(x): x
            _ = match kind:
                case Point(_): 7
                case _: 8
            _ = match mixed:
                case .Late(_): 9
                case Gone(_): 10
                case _: 11
            _ = match pair:
                case (.Off, Point(_)): 12
                case (_, Other(_)): 13
                case _: 14
    ";
    assert_eq!(
        problems(program),
        [
            "this case can't match: an int has no cases, so it's never `.Off` @ case .Off:",
            "this case can't match: the value is an int, never `Point` @ case Point(_):",
            "this case can't match: a list[int] has no cases, so it's never `.Late` @ case .Late(_):",
            "this case can't match: the value is a Point, never `Other` @ case Other(_):",
            "this case can't match: the value is a Kind, never `Point` @ case Point(_):",
            "`.Late` is a case of a Kind, and the value here can be another type too @ case .Late(_):",
            "this case can't match: the value is a Kind | int, never `Gone` @ case Gone(_):",
            "this case can't match: an int has no cases, so it's never `.Off` @ case (.Off, Point(_)):",
            "this case can't match: the value is a Point, never `Other` @ case (_, Other(_)):",
        ]
    );
}

/// Types whose fields may be missing at each step, and constants of them.
const NESTED: &str = "
struct Theme:
    title: str? = None
    tags: list[str]? = None
    count: int? = None

struct Page:
    theme: Theme? = None

SHOWN = Page()
TITLE: str? = None

def cleared(ref page: Page): page.theme = None

def dropped(ref tags: list[str]?): tags = None

def tagged(ref tags: list[str]): tags.append('new')
";

fn with_nested(program: &str) -> Vec<String> {
    problems(&format!("{NESTED}\n{}", crate::dedent(program)))
}

#[test]
fn a_check_of_a_checked_field_s_own_field_is_believed() {
    let program = "
        def a(page: Page):
            if page.theme is not None and page.theme.title is not None:
                _ = page.theme.title.upper()
            if page.theme is not None:
                if page.theme.title is None: return
                _ = page.theme.title.upper()

        def b():
            if SHOWN.theme is not None and SHOWN.theme.title is not None:
                _ = SHOWN.theme.title.upper()
            if TITLE is None: return
            _ = TITLE.upper()
            shout = () => TITLE.upper()
            _ = shout()

        def c(first: Page?) -> str:
            mut page = first
            page = None
            if first is None: return '' if page is None else 'x'
            page = first
            return page.theme.title if page is not None and page.theme is not None and page.theme.title is not None else ''
    ";
    assert_eq!(with_nested(program), [""; 0]);
}

#[test]
fn a_change_inside_a_checked_field_leaves_it_checked() {
    let program = "
        def changed(first: Theme) -> Theme:
            mut theme = first
            if theme.tags is not None:
                theme.tags[0] = 'a'
                theme.tags += ['b']
                tagged(ref theme.tags)
                for ref tag in theme.tags: tag += '!'
                theme.tags.append('c')
                theme.tags.append('d')
                for at in range(2): theme.tags.append(theme.tags[at])
            if theme.count is not None:
                for _ in range(3): theme.count += 1
            if theme.title is not None:
                theme.title = theme.title.upper()
            return theme
    ";
    assert_eq!(with_nested(program), [""; 0]);
}

#[test]
fn what_was_learned_of_a_field_ends_where_it_might_have_changed() {
    let program = "
        def after(page: Page):
            if page.theme is not None and page.theme.title is not None: pass
            _ = page.theme.title.upper()

        def replaced(first: Page):
            mut page = first
            if page.theme is not None and page.theme.title is not None:
                page.theme = Theme()
                _ = page.theme.title.upper()

        def given(first: Page):
            mut page = first
            if page.theme is not None and page.theme.title is not None:
                cleared(ref page)
                _ = page.theme.title.upper()

        def given_the_field(first: Theme):
            mut theme = first
            if theme.tags is not None:
                dropped(ref theme.tags)
                _ = theme.tags[0]

        def round_again(first: Theme):
            mut theme = first
            if theme.tags is not None:
                for _ in range(2):
                    _ = theme.tags[0]
                    theme.tags = None

        def constant():
            if TITLE is not None: pass
            _ = TITLE.upper()

        def not_the_constant(TITLE: str?):
            _ = TITLE.upper()
    ";
    assert_eq!(
        with_nested(program),
        [
            "this might be None @ page.theme.title",
            "this might be None @ page.theme.title",
            "this might be None @ page.theme.title",
            "this might be None @ theme.tags",
            "this might be None @ theme.tags",
            "this might be None @ TITLE",
            "this might be None @ TITLE",
        ]
    );
}

/// A `ref` name and what it stands for are one place: what changes through the name changes what
/// a check of the place showed, however many names there are on the way.
#[test]
fn a_change_through_a_ref_name_changes_the_place() {
    let program = "
        def through_its_field(first: Page):
            mut page = first
            ref theme = page.theme
            if page.theme is not None and page.theme.title is not None and theme is not None:
                theme.title = None
                _ = page.theme.title.upper()

        def through_itself(first: Theme):
            mut theme = first
            ref title = theme.title
            if theme.title is not None:
                title = None
                _ = theme.title.upper()

        def as_what_it_was(first: Theme):
            mut theme = first
            ref title = theme.title
            if theme.title is not None:
                title = 'night'
                _ = theme.title.upper()

        def through_two(first: Page):
            mut page = first
            ref theme = page.theme
            if theme is None: return
            if theme.title is None: return
            ref title = theme.title
            title = 'day'
            _ = theme.title.upper()

        def through_a_call(first: Theme):
            mut theme = first
            ref tags = theme.tags
            if theme.tags is not None:
                dropped(ref tags)
                _ = theme.tags[0]

        def round_again(first: Theme):
            mut theme = first
            ref tags = theme.tags
            if theme.tags is not None:
                for _ in range(2):
                    _ = theme.tags[0]
                    tags = None
    ";
    assert_eq!(
        with_nested(program),
        [
            "this might be None @ page.theme.title",
            "this might be None @ theme.title",
            "this might be None @ theme.tags",
            "this might be None @ theme.tags",
        ]
    );
}

/// A field that's been checked is still all it was declared to hold when it's passed with `ref`,
/// whatever it's reached through, and has to be checked again after.
#[test]
fn a_checked_field_goes_with_ref_where_what_it_was_declared_goes() {
    let program = "
        struct Box[T]:
            held: T

        def through_a_checked_one(first: Page):
            mut page = first
            if page.theme is not None and page.theme.tags is not None:
                dropped(ref page.theme.tags)
                if page.theme.tags is not None: pass

        def through_a_name(first: Theme?):
            mut theme = first
            if theme is not None and theme.tags is not None:
                ref tags = theme.tags
                tagged(ref tags)

        def in_a_generic(first: Box[list[str]?]):
            mut boxed = first
            if boxed.held is not None:
                dropped(ref boxed.held)
                _ = boxed.held[0]
    ";
    assert_eq!(with_nested(program), ["this might be None @ boxed.held"]);
}

/// `is` follows names, not fields, so its advice for `room.thing.steps` to ask
/// `if room.thing is Walker:` was refused in the same words once followed.
#[test]
fn a_union_in_a_field_is_told_to_be_asked_for_its_type() {
    let program = "
        struct Walker:
            steps: int

            def go(self): pass

        struct Tower:
            name: str

        struct Room:
            thing: Tower | Walker

        def f(room: Room, rooms: list[Room]) -> int:
            room.thing.go()
            steps = room.thing.steps
            return steps + rooms[0].thing.steps
    ";
    assert_eq!(
        helps(program),
        [
            "give a Tower a `def go(self)` too, or ask `if room.thing is Walker:`",
            "only `Walker` has `.steps`: ask `if room.thing is Walker:` and read `.steps` there",
            "only `Walker` has `.steps`: give it a name first, as `thing = rooms[0].thing`, then ask `if thing is Walker:` and read `.steps` there",
        ]
    );
}

/// A name given a tuple holds what a name for each of its items would: the `int` it was given, and
/// the `list[str?]` it says, which a `None` can go in.
#[test]
fn a_list_in_a_tuple_holds_the_items_its_type_says() {
    let program = "
        def f() -> int:
            words = (1, [\"a\"])
            kept: (int?, list[str?]) = words
            mut more = kept[1]
            more.append(None)
            return kept[0] + len(more)
    ";
    assert_eq!(problems(program), Vec::<String>::new());
}

const ROOMS: &str = "
struct Walker:
    steps: int

    def go(ref self): self.steps += 1

struct Tower:
    height: int

struct Pond:
    depth: float

struct Room:
    thing: Walker | Tower | Pond
    spare: (Walker | Tower)? = None

    def drain(ref self): self.thing = Tower(1)

struct House:
    room: Room

def shown[T](value: T): pass

def poke(ref room: Room): room.thing = Pond(0.5)
";

fn with_rooms(body: &str) -> String {
    format!("{ROOMS}\n{}", crate::dedent(body))
}

/// `if room.thing is Walker:` narrows the field, inside it and to what's left after one that
/// leaves, wherever a name would be narrowed.
#[test]
fn a_fields_type_is_checked_where_it_is() {
    let program = "
        def f(ref house: House, rooms: list[Room]) -> int:
            if house.room.thing is Walker:
                house.room.thing.go()
                house.room.thing.steps += 1
                return house.room.thing.steps
            if house.room.thing is Pond: return int(house.room.thing.depth) else 0
            total = sum(room.thing.steps for room in rooms if room.thing is Walker)
            for room in rooms:
                if room.thing is not Tower: continue
                shown(room.thing.height)
                if room.spare is not None and room.spare is Tower: shown(room.spare.height)
            return total + house.room.thing.height + (rooms[0].room_steps() else 0)

        extend Room:
            def room_steps(self) -> int?:
                match self.thing:
                    case Walker(): return self.thing.steps
                    case Tower(): return self.thing.height
                    case _: return None
    ";
    let program =
        program.replace("int(house.room.thing.depth) else 0", "1 if house.room.thing.depth > 0.0 else 0");
    assert_eq!(problems(&with_rooms(&program)), Vec::<String>::new());
}

/// What the check found stops holding once the field may hold another type, and the error says
/// which line did that.
#[test]
fn a_field_checked_is_checked_again_once_it_may_have_changed() {
    let program = "
        def drained(ref room: Room) -> int:
            if room.thing is Walker:
                room.drain()
                return room.thing.steps
            return 0

        def poked(ref room: Room) -> int:
            if room.thing is Walker:
                poke(ref room)
                return room.thing.steps
            return 0

        def given(ref room: Room, other: Room) -> int:
            if room.thing is Walker:
                room = other
                return room.thing.steps
            return 0

        def item(rooms: list[Room]) -> int:
            if rooms[0].thing is Walker: return rooms[0].thing.steps
            return 0
    ";
    let at = |place: &str| format!("a Pond | Tower | Walker has no field `steps` @ {place}.thing.steps");
    let program = with_rooms(program);
    assert_eq!(problems(&program), [at("room"), at("room"), at("room"), at("rooms[0]")]);
    let again = "`room.thing` was checked with `is`, but the line the note points at might have changed it: check it again after that line, with `if room.thing is Walker:`";
    assert_eq!(
        helps(&program),
        [
            again,
            again,
            again,
            "only `Walker` has `.steps`: give it a name first, as `thing = rooms[0].thing`, then ask `if thing is Walker:` and read `.steps` there",
        ]
    );
}

/// What a check showed of a place ends where a call changes it, wherever that call is written: in
/// the rest of the condition, a condition inside, a value or a comprehension, not only on a line of
/// its own. What changes another place ends nothing.
#[test]
fn a_change_inside_a_line_ends_what_a_check_showed() {
    let program = |line: &str| {
        let line = line.replace('/', "\n            ");
        with_rooms(&format!(
            "
        def refilled(ref room: Room) -> int:
            room.thing = Pond(2.0)
            return 1

        def other(ref count: int) -> int:
            count += 1
            return count

        def main(stdout: Stdout):
            mut room = Room(Walker(1))
            mut count = 0
            mut seen = 0
            {line}
            stdout.print(room, seen, count)
    "
        ))
    };
    let lines = [
        "if room.thing is Walker and C > 0:/    seen = room.thing.steps",
        "if room.thing is Walker and C > 0 and room.thing.steps > 0:/    seen = 1",
        "if room.thing is not Walker or C < 0:/    seen = 1/else:/    seen = room.thing.steps",
        "if not (room.thing is Walker and C > 0):/    seen = 1/else:/    seen = room.thing.steps",
        "if not (room.thing is not Walker or C < 0):/    seen = room.thing.steps",
        "if room.thing is Walker:/    if C > 0:/        seen = room.thing.steps",
        "if room.thing is Walker:/    if C < 0:/        seen = 1/    else:/        seen = room.thing.steps",
        "if room.thing is Walker:/    if C < 0:/        seen = 1/    elif room.thing.steps > 0:/        seen = 2",
        "if room.thing is Walker:/    if C < 0:/        seen = 1/    seen += room.thing.steps",
        "if room.thing is not Walker:/    seen = 1/elif C > 0:/    seen = room.thing.steps",
        "if room.thing is Walker:/    seen = 1 if C > 0 else 2/    seen += room.thing.steps",
        "if room.thing is Walker:/    seen = 1 if seen > 4 else C/    seen += room.thing.steps",
        "if room.thing is Walker:/    seen = sum([C for at in range(2)])/    seen += room.thing.steps",
        "if room.thing is Walker:/    seen = len([at for at in range(2) if C > 0])/    seen += room.thing.steps",
        "if room.thing is Walker:/    seen = sum([room.thing.steps + C for at in range(2)])",
        "if room.thing is Walker:/    seen = len([at for at in range(2) if room.thing.steps > 0 and C > 0])",
        "if room.thing is Walker:/    while room.thing.steps > 0 and C > 5:/        seen += 1",
        "seen = room.thing.steps if room.thing is Walker and C > 0 else 0",
        "seen = C + room.thing.steps if room.thing is Walker else 0",
    ];
    for line in lines {
        let found = problems(&program(&line.replace('C', "refilled(ref room)")));
        assert_eq!(found, ["a Pond | Tower | Walker has no field `steps` @ room.thing.steps"], "{line}");
        assert_eq!(problems(&program(&line.replace('C', "other(ref count)"))), [""; 0], "{line}");
    }
}

/// A place is written once what it's given is worked out, so one written through what a check showed
/// can't be given what a call that changes it gives.
#[test]
fn a_place_given_what_changes_the_way_to_it_is_refused() {
    let program = |line: &str| {
        with_rooms(&format!(
            "
        def refilled(ref room: Room) -> int:
            room.thing = Pond(2.0)
            return 1

        def swapped(ref thing: Walker | Pond) -> int:
            thing = Pond(2.0)
            return 1

        def lost(ref maybe: Walker?) -> int:
            maybe = None
            return 1

        def main(stdout: Stdout):
            mut room = Room(Walker(1))
            mut thing: Walker | Pond = Walker(1)
            mut maybe: Walker? = Walker(1)
            mut counts = [1]
            {line}
            stdout.print(room, thing, maybe, counts)
    "
        ))
    };
    let lines = [
        ("if room.thing is Walker: room.thing.steps = C", "refilled(ref room)", "room.thing"),
        ("if room.thing is Walker: room.thing.steps += C", "refilled(ref room)", "room.thing"),
        ("if thing is Walker: thing.steps += C", "swapped(ref thing)", "thing"),
        ("if maybe is not None: maybe.steps = C", "lost(ref maybe)", "maybe"),
    ];
    for (line, change, place) in lines {
        let said = format!("`{place}` might have changed by the time this is assigned to @ {place}");
        assert_eq!(problems(&program(&line.replace('C', change))), [said], "{line}");
        assert_eq!(problems(&program(&line.replace('C', "counts.pop() else 0"))), [""; 0], "{line}");
    }
    let another = "if room.thing is Walker: counts[0] = refilled(ref room)";
    assert_eq!(problems(&program(another)), [""; 0]);
    assert_eq!(
        helps(&program("if thing is Walker: thing.steps += swapped(ref thing)")),
        [
            "what the note points at might have changed it: work that out on a line of its own first, as `given = ...`, and check `thing` after it"
        ]
    );
}
