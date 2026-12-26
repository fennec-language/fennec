//! Changing values: names have to be `mut`, `mut` is written at both ends of a call, and
//! methods that change a value need it in a `mut` place.

use crate::{helps, in_main, problems};

const ENEMY: &str = "
struct Enemy:
    health = 100
    tags = ['boss']

    def take_damage(ref self, amount: int):
        self.health -= amount

    def is_alive(self):
        self.health > 0

    def []=(ref self, at: int, value: int):
        self.health = value
";

fn with_enemy(body: &str) -> Vec<String> {
    crate::in_main_after(ENEMY, body)
}

#[test]
fn a_types_own_index_needs_a_write_to_change_an_item() {
    let types = "
struct Part:
    x = 0.0

struct Parts:
    items: list[Part]

    def [](self, at: int) -> Part:
        return self.items[at]

struct Slots:
    items: list[Part]
    total = 0

    def [](self, at: int) -> Part:
        return self.items[at]

    def []=(ref self, at: int, value: Part):
        self.items[at] = value
";
    let only_read = "`Parts` has a `def []` but no `def []=`, so its items can't be changed";
    assert_eq!(
        crate::in_main_after(types, "mut parts = Parts(items=[])\nparts[0].x = 1.0"),
        [format!("{only_read} @ parts[0]")]
    );
    assert_eq!(
        crate::in_main_after(types, "mut parts = Parts(items=[])\nparts[0] = Part()"),
        [format!("{only_read} @ parts[0]")]
    );
    assert_eq!(
        crate::in_main_after(
            types,
            "mut slots = Slots(items=[])\nslots[0].x += 1.0\nslots[0] = Part()\nslots.total = 1\nstdout.print(slots.total)"
        ),
        Vec::<String>::new()
    );
    assert_eq!(
        crate::in_main_after(types, "slots = Slots(items=[])\nslots[0].x = 1.0"),
        ["`slots` isn't mut @ slots[0].x"]
    );
}

/// A `str` and `bytes` are values whose items can't be changed in place, `+=` included, so each
/// is refused, with the new value to give the name, and what the helps write builds. A tuple's
/// item changes at a position written as a number, as `pair[0] = 5`, natively too, but not at one
/// worked out as the program runs. What a tuple's item holds can change, as its struct's field.
#[test]
fn a_str_bytes_or_tuple_item_isnt_changed_in_place() {
    let changed = "
        mut text = 'ab'
        text[0] = 'x'
        mut data = bytes([1, 2])
        data[1] += 1
        mut pair = (10, 20)
        pair[0] = 5
        for at in range(2):
            pair[at] = at
        text = 'x' + text[1:]
        mut numbers = list(data)
        numbers[0] = 3
        pair = (5, pair[1])
        mut spots = (Spot(x=1), 2)
        spots[0].x = 5
        stdout.print(text, bytes(numbers), pair, spots[0].x)
    ";
    assert_eq!(
        crate::in_main_after("struct Spot:\n    x: int\n", changed),
        [
            "a `str` can't be changed in place @ text[0]",
            "`bytes` can't be changed in place @ data[1]",
            "a tuple's item is changed only at a position written as a number @ pair[at]",
        ]
    );
    let helps = helps(
        "def main(stdout: Stdout):\n    mut text = 'ab'\n    text[0] = 'x'\n    mut pair = (10, 20, 30)\n    \
         for at in range(3):\n        pair[at] = 5\n    stdout.print(text, pair)\n",
    );
    assert_eq!(
        helps,
        [
            "make a new one and give it to `text`, as `text = \"x\" + text[1:]`",
            "write the position out, as `pair[1] = ...`, or make a new tuple and give it to `pair`",
        ]
    );
}

/// A change through a type's `ref` form of `def []` changes the place it names, worked out where
/// the change is made, so the form only names one: `assert`s that read, then `return` the place,
/// its position worked out in the `return` itself.
#[test]
fn the_ref_form_of_def_index_only_names_a_place() {
    let ring = |body: &str| {
        format!(
            "struct Ring:\n    cells: list[int]\n\n    def [](ref self, at: int) -> int:\n{body}\n\n\
             def main(stdout: Stdout):\n    mut ring = Ring(cells=[1, 2])\n    ring[3] += 10\n    stdout.print(ring.cells)\n"
        )
    };
    let said = "`Ring`'s `ref` form of `def []` only names a place: `assert`s, then `return` the place";
    assert_eq!(
        problems(&ring("        spot = at % len(self.cells)\n        return self.cells[spot]")),
        [format!("{said} @ spot = at % len(self.cells)")]
    );
    assert_eq!(
        problems(&ring("        return self.cells[abs(at)]")),
        [format!("{said} @ self.cells[abs(at)]")]
    );
    assert_eq!(
        problems(&ring(
            "        assert 0 <= at < len(self.cells) * 2\n        return self.cells[at % len(self.cells)]"
        )),
        Vec::<String>::new()
    );
}

#[test]
fn compound_assignment_through_a_types_own_index_uses_its_operator() {
    let types = "
struct Grid:
    cells: list[int]

    def [](self, at: int) -> int:
        return self.cells[at]

    def []=(ref self, at: int, value: int):
        self.cells[at] = value

struct Writes:
    cells: list[int]

    def []=(ref self, at: int, value: int):
        self.cells[at] = value
";
    assert_eq!(
        crate::in_main_after(types, "mut g = Grid(cells=[1])\ng[0] += 1\nstdout.print(g[0])"),
        Vec::<String>::new()
    );
    assert_eq!(
        crate::in_main_after(types, "mut g = Grid(cells=[1])\ng[0] += 1.5"),
        ["can't mix int and float in `+` @ g[0] += 1.5"]
    );
    assert_eq!(crate::in_main_after(types, "g = Grid(cells=[1])\ng[0] += 1"), ["`g` isn't mut @ g[0]"]);
    assert_eq!(
        crate::in_main_after(types, "mut w = Writes(cells=[1])\nw[0] += 1"),
        ["`Writes` can't be indexed @ w[0]"]
    );
}

#[test]
fn names_change_only_when_mut() {
    assert_eq!(in_main("name = 'Ash'\nname = 'Vex'"), ["`name` isn't mut @ name"]);
    assert_eq!(in_main("count = 1\ncount += 1"), ["`count` isn't mut @ count"]);
    assert_eq!(
        in_main("mut count = 1\ncount += 1\nstdout.print(count)\ncount = 5\nstdout.print(count)"),
        Vec::<String>::new()
    );
    assert_eq!(in_main("a, b = (1, 2)\na, c = (3, 4)"), ["`a` isn't mut @ a"]);
}

#[test]
fn adding_mut_is_a_fix_to_make_by_hand() {
    let source = "def main(stdout: Stdout):\n    people = [\"Ash\"]\n    people = [\"Vex\"]\n";
    let module = fennec_syntax::parse(source).unwrap();
    let diagnostics = fennec_check::check(&module).err().unwrap();
    let [diagnostic] = diagnostics.as_slice() else { panic!("{diagnostics:?}") };
    assert!(diagnostic.fixes.is_empty(), "`fennec fix` never adds `mut`");
    let hint = diagnostic.hint.as_ref().unwrap();
    assert_eq!(hint.says, "declare it `mut people`");
    let mut fixed = source.to_owned();
    for edit in &hint.edits {
        fixed.replace_range(edit.span.start as usize..edit.span.end as usize, &edit.text);
    }
    assert!(fixed.contains("    mut people = [\"Ash\"]\n"), "{fixed}");
    // `mut` can't be written into `a, b = ...`, so that one only says how.
    assert_eq!(
        helps("def main(stdout: Stdout):\n    a, b = (1, 2)\n    a = 3\n"),
        ["declare it with `mut a = ...` if it needs to change"]
    );
    assert_eq!(
        helps("def main(stdout: Stdout):\n    n: int = 1\n    n += 2\n"),
        ["change: declare it `mut n`"]
    );
}

#[test]
fn the_fix_for_a_name_depends_on_where_it_came_from() {
    assert_eq!(helps("def main(stdout: Stdout):\n    x = 1\n    x = 2\n"), ["change: declare it `mut x`"]);
    assert_eq!(
        helps("def heal(health: int):\n    health += 1\n"),
        [
            "parameters are read-only: to change it, write `ref health` in `heal`'s parameters, and pass it with `ref` at each call"
        ]
    );
    assert_eq!(
        helps("struct A:\n    n = 1\n\n    def bump(self):\n        self.n = 2\n"),
        ["to change `self`, write `ref self` in `bump`'s parameters"]
    );
    assert_eq!(
        helps("def f(items: list[int]):\n    for item in items:\n        item += 1\n"),
        ["loop with `for ref item in items:` to change each item where it is"]
    );
}

/// A nested `def` holds what it reads from around it as it is where it's written, so a name it
/// reads can't change after it: a new value, a change through a method, a `for ref` or a `ref`
/// argument (fennec#2827). One written on each turn of a loop reads what the turn's changes left,
/// and a change before it, or to a name it doesn't read, is fine.
#[test]
fn a_name_a_nested_function_reads_doesnt_change_after_it() {
    let after = |change: &str| {
        in_main(&format!(
            "
        mut count = 1
        mut names = [\"ana\"]
        def get() -> int:
            return count + len(names)
        {change}
        stdout.print(get())
    "
        ))
    };
    let said = |name: &str, at: &str| {
        vec![format!("this changes `{name}` after `get` is written, and `get` reads it @ {at}")]
    };
    assert_eq!(after("count = 2"), said("count", "count"));
    assert_eq!(after("count += 1"), said("count", "count"));
    assert_eq!(after("names.append(\"bo\")"), said("names", "names.append(\"bo\")"));
    assert_eq!(after("for ref name in names:\n            name += \"!\""), said("names", "names"));
    assert_eq!(after("if count > 0:\n            names = []"), said("names", "names"));
    let in_loop = "
        mut total = 0
        def double() -> int:
            return total * 2
        for turn in range(3):
            total += turn + 1
            stdout.print(double())
    ";
    assert_eq!(
        in_main(in_loop),
        ["this changes `total` after `double` is written, and `double` reads it @ total"]
    );
    let fine = "
        mut total = 0
        mut other = 0
        for turn in range(3):
            total += turn + 1
            def double() -> int:
                return total * 2
            other += double()
            stdout.print(double())
        def bump(total: int) -> int:
            return total + 1
        total = bump(total)
        stdout.print(other, total)
    ";
    assert_eq!(in_main(fine), Vec::<String>::new());
}

/// A name the nested function binds itself is its own, whatever is called the same after it: a
/// local, a loop's, a comprehension's or a lock's. One it reads as well as binds elsewhere counts.
#[test]
fn a_nested_function_s_own_names_change_apart_from_those_after_it() {
    let own = "
        shared total = 4
        def first() -> int:
            mut n = 1
            n += 1
            for at in range(3):
                n += at
            lock total as held:
                n += held
            return n + sum(each for each in [1, 2])
        mut n = first()
        n += 1
        mut at = 0
        at += n
        mut each = at
        each += 1
        lock total as ref held:
            held += each
        stdout.print(n + first())
    ";
    assert_eq!(in_main(own), Vec::<String>::new());
    let both = "
        mut n = 5
        def first() -> int:
            return n + sum(n for n in [1, 2])
        n += 1
        stdout.print(first())
    ";
    assert_eq!(in_main(both), ["this changes `n` after `first` is written, and `first` reads it @ n"]);
}

#[test]
fn functions_cannot_change_the_names_around_them() {
    let program = "
        mut seen = []
        mut total = 0
        def add(n: int):
            total += n
        stdout.print(sorted([1], key=n => seen.append(n)))
    ";
    assert_eq!(
        in_main(program),
        [
            "a nested function can't change `total`, which is defined outside it @ total",
            "an arrow function can't change `seen`, which is defined outside it @ seen",
        ]
    );
    let program = "
        def f(items: list[int]):
            mut seen: list[int] = []
            def g(n: int):
                mut inner = [n]
                inner.append(n)
                inner
            [g(item) for item in items]
    ";
    assert_eq!(problems(program), Vec::<String>::new());
}

#[test]
fn arrow_function_parameters_can_change() {
    let program = "
        mut enemies = Table[Enemy]()
        id = enemies.add(Enemy())
        _ = enemies.modify(id, enemy => enemy.take_damage(5))
    ";
    let declarations = format!("from std.collections import Table\n{ENEMY}");
    assert_eq!(crate::in_main_after(&declarations, program), Vec::<String>::new());
}

#[test]
fn declaring_a_name_twice_is_a_mistake() {
    assert_eq!(in_main("x = 1\nmut x = 2"), ["`x` already exists @ x"]);
    assert_eq!(
        helps("def main(stdout: Stdout):\n    mut x = 1\n    mut x = 2\n"),
        ["to change it, write `x = ...` without `mut`"]
    );
    assert_eq!(
        helps("def main(stdout: Stdout):\n    x = 1\n    mut x = 2\n    x += 1\n"),
        ["write `mut` where `x` is first given a value, and `x = ...` here"]
    );
    assert_eq!(
        helps(
            "def grown(items: list[int]) -> list[int]:\n    mut items = items\n    items.append(1)\n    return items\n"
        ),
        ["give your own copy another name, as `mut changed = items`, and use that from here on"]
    );
    assert_eq!(in_main("total += 1"), ["`total` doesn't exist yet @ total"]);
}

#[test]
fn fields_and_items_change_only_through_mut_names() {
    let program = "
        enemy = Enemy()
        enemy.health = 5
        mut other = Enemy()
        other.health = 5
        other.health += 1
        scores = [1]
        scores[0] = 2
        mut grid = [0]
        grid[0] += 1
    ";
    assert_eq!(with_enemy(program), ["`enemy` isn't mut @ enemy.health", "`scores` isn't mut @ scores[0]"]);
}

/// `ref target = enemies[0]` names a field or an item of something held in a mut name, under a
/// name of its own: not a whole name, not something worked out, and not through itself.
#[test]
fn a_ref_names_a_field_or_item_of_a_mut_name() {
    let program = "
        enemies = [Enemy()]
        ref first = enemies[0]
        first.health = 1
        mut others = [Enemy()]
        ref other = others[0]
        other.health = 2
        ref whole = others
        ref made = Enemy()
        ref others = others[0]
    ";
    let a_place = "a `ref` names a field or an item, like `ref unit = units[at]`";
    assert_eq!(
        with_enemy(program),
        [
            "`enemies` isn't mut @ enemies[0]".to_owned(),
            format!("{a_place} @ others"),
            format!("{a_place} @ Enemy()"),
            "`others` is already the name this `ref` reaches through @ others".to_owned(),
        ]
    );
}

#[test]
fn methods_that_change_their_value_need_a_mut_place() {
    let program = "
        enemy = Enemy()
        enemy.take_damage(1)
        stdout.print(enemy.is_alive())
        mut hero = Enemy()
        hero.take_damage(1)
        _ = Enemy().take_damage(1)
        enemy[0] = 5
        hero[0] = 5
    ";
    assert_eq!(
        with_enemy(program),
        [
            "`enemy` isn't mut @ enemy",
            "`take_damage` changes its value, so call it on something held in a mut name @ Enemy()",
            "`enemy` isn't mut @ enemy",
        ]
    );
}

#[test]
fn builtin_methods_that_change_a_value_need_a_mut_place() {
    let changing = [
        "items.append(1)",
        "items.extend([1])",
        "items.insert(0, 1)",
        "items.clear()",
        "items.reverse()",
        "items.remove(1)",
        "items.remove_where(n => n > 1)",
        "items.sort()",
        "items.pop()",
        "table.pop(1)",
        "table.clear()",
        "bag.add(1)",
        "bag.discard(1)",
        "bag.remove(1)",
        "bag.clear()",
        "pool.add(1)",
        "pool.clear()",
    ];
    for call in changing {
        // What a change gives back is thrown away on purpose, so only `mut` is in question.
        let program = format!("items = [1]\ntable = {{1: 2}}\nbag = {{1}}\npool = Table[int]()\n_ = {call}");
        let name = call.split('.').next().unwrap_or_default();
        let problems = crate::in_main_after("from std.collections import Table", &program);
        assert_eq!(problems, [format!("`{name}` isn't mut @ {name}")], "{call}");
    }
    let reading = "items = [1]\nstdout.print(items.index(1), items.count(1), 'a'.upper())";
    assert_eq!(in_main(reading), Vec::<String>::new());
    assert_eq!(
        in_main("[1, 2].append(3)"),
        [
            "`append` changes it, so call it on something held in a mut name, like `items.append(...)` @ [1, 2]"
        ]
    );
}

#[test]
fn mut_arguments_match_mut_parameters() {
    let program = "
        def heal(ref health: int, amount: int):
            health += amount

        def main(stdout: Stdout):
            mut health = 1
            heal(health, 1)
            heal(ref health, ref health)
            heal(ref health, 1)
            fixed = 1
            heal(ref fixed, 1)
            heal(ref 3, 1)
    ";
    assert_eq!(
        problems(program),
        [
            "`heal` changes `health`, so it has to be passed with `ref` @ health",
            "`heal` doesn't change `amount`, so it shouldn't be passed with `ref` @ health",
            "`fixed` isn't mut @ fixed",
            "only a name, or a field or item of one, can be passed with `ref` @ 3",
        ]
    );
    assert_eq!(
        helps("def f(ref n: int):\n    n += 1\n\ndef g():\n    mut n = 1\n    f(n)\n"),
        ["write `ref` before the argument, so readers can see it changes"]
    );
}

#[test]
fn for_mut_needs_a_mut_place() {
    let program = "
        def bump(ref scores: list[int], fixed: list[int]):
            for ref score in scores:
                score += 1
            for ref score in fixed:
                score += 1
            for ref n in [1, 2]:
                n += 1
            for score in scores:
                score += 1
    ";
    assert_eq!(
        problems(program),
        [
            "`fixed` isn't `ref` @ fixed",
            "`for ref` changes each item, so loop over something held in a mut name @ [1, 2]",
            "`score` isn't `ref` @ score",
        ]
    );
}

/// `for at, ref item in enumerate(items)` changes each item where it is, with its position: it
/// takes a place, as `for ref` does, and `ref` goes only before the second name. A dict's
/// `.items()` takes it too, its values changed where they are.
#[test]
fn enumerate_with_ref_changes_each_item_where_it_is() {
    let program = "
        def bump(ref scores: list[int], fixed: list[int], ref more: dict[str, int]):
            for at, ref score in enumerate(scores):
                score += at
            for at, ref score in enumerate(fixed):
                score += at
            for at, ref one in enumerate(range(3)):
                one += at
            for key, ref value in more.items():
                pass
    ";
    assert_eq!(
        problems(program),
        [
            "`fixed` isn't `ref` @ fixed",
            "`for ref` changes each item, so loop over something held in a mut name @ range(3)",
        ]
    );
    let grows = "def bump(ref scores: list[int]):\n    for at, ref score in enumerate(scores):\n        scores.append(at)\n";
    assert_eq!(problems(grows), ["you can't change `scores` while looping over it @ scores.append(at)"]);
    let first =
        "def bump(ref scores: list[int]):\n    for ref at, score in enumerate(scores):\n        pass\n";
    assert_eq!(problems(first), ["parse: `ref` goes before the name whose item changes"]);
}

#[test]
fn values_and_builtins_do_not_take_mut() {
    let program = "
        mut n = 1
        mut s = 'a'
        stdout.print(sorted(ref s), Enemy(ref n), 'a'.startswith(ref s), copy(Enemy(), ref n))
    ";
    assert_eq!(
        with_enemy(program),
        [
            "`sorted` doesn't change its arguments, so don't pass `ref` @ sorted(ref s)",
            "building a value doesn't change its arguments, so don't pass `ref` @ n",
            "`startswith` doesn't change `prefix`, so it shouldn't be passed with `ref` @ s",
            "`copy` doesn't change its arguments, so don't pass `ref` @ copy(Enemy(), ref n)",
            "name the field to change, like `health=50` @ n",
        ]
    );
}

#[test]
fn only_places_can_be_assigned() {
    let program = "
        def make():
            [1]

        def main(stdout: Stdout):
            make()[0] = 1
    ";
    assert_eq!(problems(program), ["this can't be assigned to @ make()[0]"]);
}

#[test]
fn a_parallel_loop_changes_its_own_items() {
    let text = "struct Unit:\n    hp: int\n\ndef main(stdout: Stdout):\n    mut units = [Unit(hp=1)]\n    \
        for ref unit in parallel(units):\n        unit.hp += 1\n        bonus = unit.hp * 2\n        stdout.print(bonus)\n";
    let empty: [&str; 0] = [];
    assert_eq!(problems(text), empty);
}

#[test]
fn a_parallel_loop_cant_change_names_outside_it() {
    let text = "def main(stdout: Stdout):\n    mut hps = [1, 2]\n    mut total = 0\n    mut log: list[int] = []\n    \
        for ref hp in parallel(hps):\n        total += hp\n        log.append(hp)\n    for hp in parallel(hps):\n        total = hp\n";
    assert_eq!(
        problems(text),
        [
            "a `parallel` loop can't change `total`, which is outside it @ total",
            "a `parallel` loop can't change `log`, which is outside it @ log",
            "a `parallel` loop can't change `total`, which is outside it @ total",
        ]
    );
}

/// `rows[0].append(3)` and `bump(ref rows[0])` passed the check, as only a change to a whole name was
/// found, and every round changed the one list at once.
#[test]
fn a_parallel_loop_cant_change_what_a_name_outside_it_holds() {
    const START: &str = "struct Part:\n    size: int\n    tags = list[str]()\n    def grow(ref self) -> int:\n        \
        self.size += 1\n        return self.size\n\ndef bump(ref part: Part): part.size += 1\n\n\
        def main(stdout: Stdout):\n    mut rows = [[1], [2]]\n    mut parts = [Part(1)]\n    mut by_name = {'a': Part(1)}\n";
    let refused = |name: &str, line: &str| {
        let problems = problems(&format!("{START}    for at in parallel(range(2)):\n        {line}\n"));
        let message = format!("a `parallel` loop can't change `{name}`, which is outside it");
        assert!(matches!(problems.as_slice(), [one] if one.starts_with(&message)), "{line}: {problems:?}");
    };
    for line in ["rows[0].append(3)", "rows[at].sort()", "rows[0].extend([1])", "rows[at][0] += 1"] {
        refused("rows", line);
    }
    for line in [
        "_ = parts[0].grow()",
        "stdout.print(parts[0].grow())",
        "parts[0].tags.append('a')",
        "bump(ref parts[0])",
        "ref part = parts[0]\n        part.size = 3",
        "for ref tag in parts[0].tags: tag += '!'",
    ] {
        refused("parts", line);
    }
    refused("by_name", "by_name['a'].tags.clear()");
    let listed =
        problems(&format!("{START}    stdout.print([rows[0].pop() for at in parallel(range(2))])\n"));
    assert_eq!(listed, ["a `parallel` comprehension can't change `rows`, which is outside it @ rows[0]"]);
    let own = "    for ref part in parallel(parts):\n        part.tags.append('a')\n        _ = part.grow()\n        \
        mut mine = [Part(4)]\n        mine[0].tags.append('b')\n        part.tags.extend(mine[0].tags)\n";
    let none: [&str; 0] = [];
    assert_eq!(problems(&format!("{START}{own}")), none);
}

/// Reading what a `parallel` loop changes, through a `ref` name for it, stopped the build with an
/// internal error.
#[test]
fn a_parallel_loop_cant_read_what_it_changes_through_a_ref() {
    let program = |before: &str, looped: &str, read: &str| {
        format!(
            "struct World:\n    sizes = [1, 2]\n    by_name = {{'a': [1]}}\n\ndef main():\n    mut world = World()\n    \
             ref {before}\n    for ref size in parallel({looped}): size += {read}\n"
        )
    };
    let reads = |looped: &str| {
        format!(
            "a `for ref` over `parallel({looped})` can't read `{looped}` in its body: its rounds run at once, and the others change it as it reads @ {looped}"
        )
    };
    assert_eq!(problems(&program("all = world.sizes", "all", "world.sizes[0]")), [reads("all")]);
    assert_eq!(
        problems(&program("all = world.by_name['a']", "all", "world.by_name['a'][0]")),
        [reads("all")]
    );
    assert_eq!(problems(&program("all = world.sizes", "world.sizes", "all[0]")), [reads("world.sizes")]);
    let used_after = program("all = world.sizes", "world.sizes", "1\n    all.append(3)");
    let while_held = "this changes `world.sizes[...]` while `all` is a `ref` to `world.sizes` @ world.sizes";
    assert_eq!(problems(&used_after), [while_held]);
}

/// Whatever way a round changes something from outside it: through a field, an item, a method of
/// the program's own, a `ref` argument, or a comprehension inside it. A comprehension over
/// `parallel` has the same rounds, in its item, its key and its `if`, and gave a wrong answer:
/// each round changed a copy, so the change was lost.
#[test]
fn no_parallel_round_changes_what_is_outside_it() {
    let held = "
        struct Bag:
            many: list[int]

            def take(ref self) -> int:
                return self.many.pop() else 0

        def bump(ref at: int, by: int) -> int:
            at += by
            return at

        def main(stdout: Stdout):
            mut xs = [1, 2]
            mut at = 1
            mut bag = Bag(many=[1, 2])
            mut names = {1: 'a'}
            {line}
            stdout.print(xs, at, bag, names)
    ";
    let looped = [
        ("_ = bag.many.pop()", "bag", "bag.many"),
        ("_ = bag.take()", "bag", "bag"),
        ("bag.many[0] = n", "bag", "bag.many[0]"),
        ("_ = [bump(ref at, k) for k in range(2)]", "at", "at"),
        ("_ = [xs.pop() for _ in parallel(range(2))]", "xs", "xs"),
    ];
    for (body, name, at) in looped {
        let what = if body.contains("parallel") { "comprehension" } else { "loop" };
        let program = held.replace("{line}", &format!("for n in parallel(range(2)): {body}"));
        let said = format!("a `parallel` {what} can't change `{name}`, which is outside it @ {at}");
        assert_eq!(problems(&program), [said], "{body}");
    }
    let made = [
        ("[xs.pop() for n in parallel(range(2))]", "xs", "xs"),
        ("[bag.take() for n in parallel(range(2))]", "bag", "bag"),
        ("[bump(ref bag.many[0], n) for n in parallel(range(2))]", "bag", "bag.many[0]"),
        ("[n for n in parallel(range(2)) if bump(ref at, n) > 1]", "at", "at"),
        ("{n: bump(ref at, n) for n in parallel(range(2))}", "at", "at"),
        ("{bump(ref at, n) for n in parallel(range(2))}", "at", "at"),
        ("{n: names.pop(n) else '' for n in parallel(range(2))}", "names", "names"),
        ("sum(bump(ref at, n) for n in parallel(range(2)))", "at", "at"),
        ("[[bump(ref at, k) for k in range(2)] for n in parallel(range(2))]", "at", "at"),
    ];
    for (value, name, at) in made {
        let program = held.replace("{line}", &format!("stdout.print({value})"));
        let said = format!("a `parallel` comprehension can't change `{name}`, which is outside it @ {at}");
        assert_eq!(problems(&program), [said], "{value}");
    }
    // What a round made is its own to change, and what isn't over `parallel` runs in turn.
    let empty: [&str; 0] = [];
    for value in
        ["[[bump(ref at, k) for k in range(2)] for n in range(2)]", "[at + n for n in parallel(range(2))]"]
    {
        let program = held.replace("{line}", &format!("stdout.print({value})"));
        assert_eq!(problems(&program), empty, "{value}");
    }
    let own = "for n in parallel(range(2)):\n                mut own = [n]\n                own.append(n)\n                stdout.print(own.pop())";
    assert_eq!(problems(&held.replace("{line}", own)), empty);
}

/// `parallel` runs its rounds at once, so a round can't leave the function, with `return` or
/// `yield`, as a statement, in a nested block or in an `except` arm, and a `for ref` round can't
/// read what it goes over. A function or arrow function written in a round has its own `return`,
/// and `continue` and `break` stay in the loop.
#[test]
fn a_parallel_round_cant_do_what_needs_its_rounds_one_at_a_time() {
    let leaves = "a `parallel` round can't `{word}`: its rounds run at once, so one can't leave the function while the others run @ {at}";
    let left = |word: &str, at: &str| leaves.replace("{word}", word).replace("{at}", at);
    let reads = "a `for ref` over `parallel(kept)` can't read `kept` in its body: its rounds run at once, and the others change it as it reads @ kept";
    let source = "
        error Odd:
            number: int

        def halved(number: int) -> int fails Odd:
            if number % 2 == 1:
                fail Odd(number)
            return number // 2

        def first_big(items: list[int]) -> int:
            for item in parallel(items):
                if item > 10:
                    return item
            return -1

        def first_odd(items: list[int]) -> int:
            for item in parallel(items):
                _ = halved(item) except why:
                    return why.number
            return 0

        def bigs(items: list[int]) -> Iterator[int]:
            for item in parallel(items):
                yield item

        def raised(spots: list[int]) -> list[int]:
            mut kept = spots
            for ref spot in parallel(kept):
                spot = kept[0] + 1
            return kept

        def main(stdout: Stdout):
            stdout.print(first_big([1, 20]), first_odd([2, 3]), list(bigs([1])), raised([1, 2]))
    ";
    assert_eq!(
        problems(source),
        [
            left("return", "return item"),
            left("return", "return why.number"),
            left("yield", "yield item"),
            reads.to_owned()
        ]
    );
    let help = "`continue` ends this round, and `break` stops new rounds from starting";
    assert_eq!(helps(source)[..3], [help, help, help]);
    let fine = "
        def doubled(n: int) -> int:
            return n * 2

        def main(stdout: Stdout):
            mut kept = [1, 2, 3]
            first = kept[0]
            for item in parallel(kept):
                if item == 2:
                    continue
                if item > 5:
                    break
                def tripled(n: int) -> int:
                    return n * 3
                stdout.print(tripled(item), doubled(item))
            for ref spot in parallel(kept):
                spot += first
            stdout.print(kept)
    ";
    let empty: [&str; 0] = [];
    assert_eq!(problems(fine), empty);
}

/// `parallel(xs)` runs the rounds of the loop or comprehension straight over it, or adds a `sum`'s
/// parts at once. Anywhere else it was a list that something went through one item at a time.
#[test]
fn parallel_with_no_loop_straight_over_it_is_refused() {
    let alone = "`parallel` runs the rounds of a loop at once, and there's no loop straight over it here";
    let said = |line: &str| {
        problems(&format!(
            "def total(items: list[int]) -> int:\n    return sum(items)\n\n\
             def main(stdout: Stdout):\n    mut items = [1, 2, 3]\n    {line}\n"
        ))
    };
    for line in [
        "stdout.print(max(parallel(items)))",
        "stdout.print(list(parallel(items)))",
        "stdout.print(total(parallel(items)))",
        "kept = parallel(items)\n    stdout.print(kept)",
        "for left, right in zip(items, parallel(items)):\n        stdout.print(left, right)",
        "for item in reversed(parallel(items)):\n        stdout.print(item)",
        "for item in parallel(parallel(items)):\n        stdout.print(item)",
        "for item in (parallel(items) if len(items) > 2 else items):\n        stdout.print(item)",
        "stdout.print([at + len(pair) for at, pair in enumerate([parallel(items)])])",
    ] {
        assert_eq!(said(line), [format!("{alone} @ parallel(items)")], "{line}");
    }
    for line in [
        "stdout.print(sum(parallel(items)), sum(parallel(items), start=2))",
        "stdout.print([at * item for at, item in enumerate(parallel(items))], list(item for item in parallel(items)))",
        "for at, item in enumerate(parallel(items)):\n        stdout.print(at, item)",
        "for at, ref item in enumerate(parallel(items)):\n        item += at",
        "for pair in enumerate(parallel(items)):\n        stdout.print(pair)",
        "for at, item in parallel(enumerate(items)):\n        stdout.print(at, item)",
    ] {
        assert_eq!(said(line), Vec::<String>::new(), "{line}");
    }
}

/// `enumerate(parallel(items))` runs its rounds at once as `parallel(items)` does, so the same is
/// refused in one, and its position is no more the round's to change than any loop's.
#[test]
fn a_round_that_knows_its_position_changes_only_its_item() {
    let said = |line: &str| {
        problems(&format!(
            "def main(stdout: Stdout):\n    mut items = [1, 2, 3]\n    mut most = 0\n    {line}\n    stdout.print(most)\n"
        ))
    };
    let outside = "a `parallel` loop can't change `most`, which is outside it @ most";
    assert_eq!(said("for at, item in enumerate(parallel(items)):\n        most = at + item"), [outside]);
    assert_eq!(
        said("for at, ref item in enumerate(parallel(items)):\n        item = at\n        most += 1"),
        [outside]
    );
    assert_eq!(
        said("for at, ref item in enumerate(parallel(items)):\n        at += item"),
        ["`at` isn't `ref` @ at"]
    );
    assert_eq!(
        said("for at, ref item in enumerate(parallel(items)):\n        item = items[0] + at"),
        [
            "a `for ref` over `parallel(items)` can't read `items` in its body: its rounds run at once, and the others change it as it reads @ items"
        ]
    );
    let served = "from std.net import Net, NetError\n\ndef main(net: Net, stdout: Stdout) fails NetError:\n    with net.listen(0)? as server:\n        \
        for at, conn in enumerate(parallel(server)):\n            stdout.print(at, conn)\n";
    assert_eq!(
        problems(served),
        [
            "`enumerate` can't number a server's connections, whose rounds run as each one comes @ enumerate(parallel(server))"
        ]
    );
}

#[test]
fn a_plain_name_read_from_a_place_says_where_to_write() {
    let types = "struct Stats:\n    mana = 1\n\nstruct Unit:\n    stats: Stats\n    health = 1\n\n    def heal(ref self):\n        self.health += 1\n";
    let start = "mut units = [Unit(stats=Stats())]\nat = 0\n";
    let help = |body: &str| {
        let lines = format!("{start}{body}").trim_end().replace('\n', "\n    ");
        helps(&format!("{types}\ndef main(stdout: Stdout):\n    {lines}\n"))
    };
    for (body, said) in [
        (
            "target = units[at]\ntarget.health -= 10\n",
            "to change `units`: write to `units[at].health`, or name the place with `ref target = units[at]`",
        ),
        (
            "target = units[0]\ntarget.stats.mana = 2\n",
            "to change `units`: write to `units[0].stats.mana`, or name the place with `ref target = units[0]`",
        ),
        (
            "target = units[at]\ntarget.heal()\n",
            "to change `units`: write to `units[at]`, or name the place with `ref target = units[at]`",
        ),
        (
            "stats = units[at].stats\nstats.mana += 1\n",
            "to change `units`: write to `units[at].stats.mana`, or name the place with `ref stats = units[at].stats`",
        ),
    ] {
        assert_eq!(help(body), [said], "{body}");
    }
    assert_eq!(help("plain = Stats()\nplain.mana = 2\n"), ["change: declare it `mut plain`"]);
}

#[test]
fn a_name_that_hides_a_mut_one_says_so() {
    let said = "this `k` is a new name, which hides the `mut k` around it @ k";
    let types = "enum Sized:\n    Small(size: int)\n";
    for body in [
        "mut k = 0\nmatch Sized.Small(size=1):\n    case .Small(k):\n        k += 1\nstdout.print(k)\n",
        "mut k = 0\nfor k in range(3):\n    k += 1\nstdout.print(k)\n",
    ] {
        assert_eq!(crate::in_main_after(types, body), [said], "{body}");
    }
    assert_eq!(crate::in_main_after(types, "k = 0\nk += 1\nstdout.print(k)\n"), ["`k` isn't mut @ k"]);
}

#[test]
fn a_generator_cant_change_whats_around_it() {
    let empty: [&str; 0] = [];
    let bump = "def bump(ref k: int) -> int:\n    k += 1\n    return k\n";
    let told = |name: &str, at: &str| {
        vec![format!("a generator kept for later can't change `{name}`, which is defined outside it @ {at}")]
    };
    let kept = "mut k = 1\ng = (bump(ref k) for x in range(3))\nstdout.print(list(g), k)\n";
    assert_eq!(crate::in_main_after(bump, kept), told("k", "k"));
    let method = "mut xs = [1, 2]\ng = (xs.pop() for x in range(2))\nstdout.print(list(g), xs)\n";
    assert_eq!(crate::in_main_after(bump, method), told("xs", "xs"));
    let looped =
        "mut k = 1\nfor one in (bump(ref k) for x in range(3)):\n    stdout.print(one)\nstdout.print(k)\n";
    assert_eq!(crate::in_main_after(bump, looped), told("k", "k"));
    // Written right inside what uses it, it only reads too.
    let around = |at: &str| vec![format!("this generator changes `k`, a name around it @ {at}")];
    for used in ["sum", "min", "max", "sorted", "list", "set"] {
        let body = format!("mut k = 1\nstdout.print({used}(bump(ref k) for x in range(3)), k)\n");
        assert_eq!(crate::in_main_after(bump, &body), around("bump(ref k)"), "{body}");
    }
    let asked = "mut k = 1\nstdout.print(any(bump(ref k) > 9 for x in range(3)), k)\n";
    assert_eq!(crate::in_main_after(bump, asked), around("bump(ref k)"));
    let method = "mut xs = [1, 2]\nstdout.print(sum(xs.pop() else 0 for x in range(2)), xs)\n";
    assert_eq!(
        crate::in_main_after(bump, method),
        ["this generator changes `xs`, a name around it @ xs.pop()"]
    );
    let own = "xs = [[1], [2]]\nstdout.print(sum(len(inner) for inner in xs))\n";
    assert_eq!(crate::in_main_after(bump, own), empty);
    let read = "k = 1\ng = (k + x for x in range(3))\nstdout.print(list(g))\n";
    assert_eq!(crate::in_main_after(bump, read), empty);
}

#[test]
fn a_parallel_loop_can_change_a_shared_value_outside_it() {
    let source = "struct Counter:\n    total = 0\n\n    def add(ref self, amount: int):\n        self.total += amount\n\n\
                  def main(stdout: Stdout):\n    shared counter = Counter()\n    mut hps = [1, 2]\n    \
                  for ref hp in parallel(hps):\n        lock counter as ref held:\n            held.add(hp)\n            \
                  held.total += hp\n        hp += 1\n    lock counter as seen:\n        stdout.print(seen.total, hps)\n";
    assert_eq!(problems(source), Vec::<String>::new());
}

/// Inside a `ref` case, what the `match` is over changes only through the case's names, as what
/// a `for ref` loops over does: the case is put back as its body ends, over a write made another
/// way, or into a place that's gone (fennec#2828). A case without `ref` may change it.
#[test]
fn a_ref_case_s_place_changes_only_through_its_names() {
    let program = |body: &str| {
        problems(&format!(
            "enum Kind:\n    Button(clicks: int)\n    Label(text: str)\n\n\
             def main(stdout: Stdout):\n    mut kinds: list[Kind] = [.Button(clicks=0)]\n    \
             match kinds[0]:\n        case .Button(ref clicks):\n            clicks += 1\n{body}        \
             case .Label(text):\n            kinds[0] = .Label(text=text + \"!\")\n    stdout.print(kinds)\n"
        ))
    };
    let refused =
        |at: &str| vec![format!("you can't change `kinds` while a `ref` case changes `kinds[0]` @ {at}")];
    assert_eq!(program("            kinds[0] = .Label(text=\"now\")\n"), refused("kinds[0]"));
    assert_eq!(program("            kinds.clear()\n"), refused("kinds.clear()"));
    assert_eq!(program("            kinds = []\n"), refused("kinds"));
    assert_eq!(program(""), Vec::<String>::new());
}

/// What a function changes with a `ref` case is changed for its caller too: a loop over the place, or
/// a `ref` case on it, lost one of the two changes without a word.
#[test]
fn a_ref_case_changes_what_its_match_is_over() {
    let program = |body: &str| {
        problems(&format!(
            "enum Kind:\n    Button(clicks: int, label: str)\n    Empty\n\n\
             def click(ref kind: Kind):\n    match kind:\n        case .Button(ref clicks, _): clicks += 1\n        case .Empty: pass\n\n\
             def main(stdout: Stdout):\n    mut kinds: list[Kind] = [.Button(clicks=0, label=\"a\")]\n{body}    stdout.print(kinds)\n"
        ))
    };
    let looping = |at: &str| vec![format!("you can't change `kinds` while looping over it @ {at}")];
    assert_eq!(
        program("    for ref kind in kinds:\n        click(ref kinds[0])\n        click(ref kind)\n"),
        looping("kinds[0]")
    );
    assert_eq!(
        program("    for kind in kinds:\n        click(ref kinds[0])\n        stdout.print(kind)\n"),
        looping("kinds[0]")
    );
    assert_eq!(
        program(
            "    for ref kind in kinds:\n        match kinds[0]:\n            case .Button(ref clicks, _): clicks += 1\n            case .Empty: pass\n        click(ref kind)\n"
        ),
        looping("kinds[0]")
    );
    let in_a_case = |line: &str| {
        program(&format!(
            "    match kinds[0]:\n        case .Button(ref clicks, label):\n            {line}\n            clicks += len(label)\n        case .Empty: pass\n"
        ))
    };
    assert_eq!(
        in_a_case("click(ref kinds[0])"),
        ["you can't change `kinds` while a `ref` case changes `kinds[0]` @ kinds[0]"]
    );
    assert_eq!(in_a_case("mut other = kinds[0]\n            click(ref other)"), Vec::<String>::new());
}

/// `case .Button(ref clicks):` names the field itself: the `match` is a statement over a place
/// in a mut name, giving back nothing, and the `ref` is right inside a case's parentheses, beside
/// names, `_`s and literals.
#[test]
fn a_ref_case_changes_a_field_of_a_place() {
    let program = |body: &str| {
        problems(&format!(
            "enum Kind:\n    Button(clicks: int, label: str)\n    Empty\n\n\
             struct Pair:\n    first: Kind\n    second: Kind\n\n\
             def make() -> Kind:\n    .Empty\n\n\
             def main(stdout: Stdout):\n    mut kind = Kind.Button(clicks=0, label='a')\n    plain = Kind.Empty\n{body}"
        ))
    };
    let empty: [&str; 0] = [];
    assert_eq!(
        program(
            "    match kind:\n        case .Button(ref clicks, _):\n            clicks += 1\n        case _:\n            pass\n"
        ),
        empty
    );
    assert_eq!(
        program(
            "    match plain:\n        case .Button(ref clicks, _):\n            clicks += 1\n        case _:\n            pass\n"
        ),
        ["`plain` isn't mut @ plain"]
    );
    assert_eq!(
        program(
            "    match make():\n        case .Button(ref clicks, _):\n            clicks += 1\n        case _:\n            pass\n"
        ),
        ["a `ref` case changes what the `match` is over, which has to be a place @ make()"]
    );
    let found = program(
        "    count = match kind:\n        case .Button(ref clicks, _): clicks\n        case _: 0\n    stdout.print(count)\n",
    );
    assert_eq!(found.len(), 1, "{found:?}");
    assert!(found[0].starts_with("a `match` with a `ref` case is a statement of its own"), "{found:?}");
    let found = program(
        "    stdout.print(lasts(ref kind))\n\ndef lasts(ref kind: Kind) -> int:\n    match kind:\n        case .Button(ref clicks, _): clicks\n        case _: 0\n",
    );
    assert_eq!(found.len(), 1, "{found:?}");
    assert!(found[0].starts_with("a `match` with a `ref` case gives back nothing"), "{found:?}");
}

/// A `ref` case is refused where it can't be put back: over anything but an enum's case, as a
/// struct or a union, where it would name the place it changes for something else, and in
/// `assert ... fails`, which has nothing to change. Each of these was let through before, and
/// writing it in then went round and round.
#[test]
fn a_ref_case_is_refused_where_it_cant_be_put_back() {
    let struct_case = problems(
        "struct Point:\n    x: int\n    y: int\n\n\
         def main(stdout: Stdout):\n    mut point = Point(x=1, y=2)\n    match point:\n        case Point(ref x, _):\n            x += 1\n    stdout.print(point)\n",
    );
    assert_eq!(struct_case.len(), 1, "{struct_case:?}");
    assert!(
        struct_case[0].starts_with("a `ref` case changes a field of one of an enum's cases"),
        "{struct_case:?}"
    );
    let union_case = problems(
        "struct Circle:\n    radius: float\n\nstruct Square:\n    side: float\n\ntype Shape = Circle | Square\n\n\
         def main(stdout: Stdout):\n    mut shape: Shape = Circle(radius=1.0)\n    match shape:\n        case Circle(ref radius):\n            radius += 1.0\n        case Square(ref side):\n            side += 1.0\n    stdout.print(shape)\n",
    );
    assert_eq!(union_case.len(), 2, "{union_case:?}");
    assert!(
        union_case
            .iter()
            .all(|found| found.starts_with("a `ref` case changes a field of one of an enum's cases")),
        "{union_case:?}"
    );
    let renamed = problems(
        "enum Kind:\n    Group(size: int)\n    Empty\n\n\
         def main(stdout: Stdout):\n    mut kinds = [Kind.Group(size=1)]\n    match kinds[0]:\n        case .Group(ref kinds):\n            kinds += 1\n        case _:\n            pass\n    stdout.print(kinds)\n",
    );
    assert!(
        renamed.iter().any(|found| found.starts_with(
            "`kinds` holds what this `match` changes, so a case can't name something else `kinds`"
        )),
        "{renamed:?}"
    );
    let asserted = problems(
        "error Oops:\n    line: int\n\ndef load() -> int fails Oops:\n    fail Oops(line=3)\n\n\
         def main(stdout: Stdout):\n    stdout.print(0)\n\ntest \"it fails\"():\n    assert load() fails Oops(ref line)\n",
    );
    assert!(
        asserted.iter().any(|found| found.starts_with("`ref` has nothing to change in `assert ... fails`")),
        "{asserted:?}"
    );
    // The other shapes a review found going round and round: an error with no cases, and a union
    // matched at an index. Each is refused, and checking it ends.
    let refused = "a `ref` case changes a field of one of an enum's cases";
    let error_case = problems(
        "error Oops:\n    line: int\n\n\
         def main(stdout: Stdout):\n    mut oops = Oops(line=1)\n    match oops:\n        case Oops(ref line):\n            line += 1\n    stdout.print(oops)\n",
    );
    assert!(error_case.iter().any(|found| found.starts_with(refused)), "{error_case:?}");
    let indexed_union = problems(
        "struct Circle:\n    radius: float\n\nstruct Square:\n    side: float\n\ntype Shape = Circle | Square\n\n\
         def main(stdout: Stdout):\n    mut shapes: list[Shape] = [Circle(radius=1.0)]\n    at = 0\n    match shapes[at]:\n        case Circle(ref radius):\n            radius += 1.0\n        case Square(ref side):\n            side += 1.0\n    stdout.print(shapes)\n",
    );
    assert!(indexed_union.iter().any(|found| found.starts_with(refused)), "{indexed_union:?}");
    // An optional enum ends too, refused or written in.
    let optional = problems(
        "enum Slot:\n    Held(count: int)\n    Empty\n\n\
         def main(stdout: Stdout):\n    mut slot: Slot? = Slot.Held(count=1)\n    match slot:\n        case .Held(ref count):\n            count += 1\n        case _:\n            pass\n    stdout.print(slot)\n",
    );
    assert!(optional.len() <= 2, "{optional:?}");
}

/// `embed` is now `embed_file`, and `fennec fix` renames it.
#[test]
fn embed_is_renamed_to_embed_file() {
    let module =
        fennec_syntax::parse("def main(stdout: Stdout):\n    stdout.print(embed(\"data.bin\").len())\n")
            .unwrap();
    let diagnostics = fennec_check::check(&module).err().unwrap_or_default();
    let [diagnostic] = diagnostics.as_slice() else { panic!("{diagnostics:?}") };
    assert_eq!(diagnostic.message, "`embed` doesn't exist");
    let fixed: Vec<&str> = diagnostic.fixes.iter().map(|fix| fix.text.as_str()).collect();
    assert_eq!(fixed, ["embed_file"]);
}

/// Names, fields and items on the left of one `=` are each held to what they are on their own:
/// what they're in has to change, and each value fits its own, taking its type from there.
#[test]
fn several_places_are_each_held_to_what_they_take() {
    let types = "
enum Mood:
    Calm
    Angry

enum Sky:
    Calm
    Grey

struct Fox:
    name: str
    mood: Mood
    speed: float
    small: u8

struct Board:
    cells: list[int]

    def [](self, at: int) -> int:
        return self.cells[at]

    def []=(ref self, at: int, value: float):
        self.cells[at] = int(value)

def pair() -> (int, str):
    return 1, 'a'

def go():
    pass

def main(stdout: Stdout):
    mut fox = Fox(name='Ash', mood=.Calm, speed=1, small=1)
    mut board = Board(cells=[1, 2])
    mut sky = Sky.Grey
    mut items = [1, 2]
    fixed = [1, 2]
    mut text = 'ab'
    mut known: list[LiteralStr] = ['a']
    shared held = Fox(name='Vex', mood=.Calm, speed=1, small=1)
    lock held:
        stdout.print(held)
";
    let said = |line: &str| {
        problems(&format!(
            "{types}    {line}\n    stdout.print(fox, board, sky, items, fixed, text, known)\n"
        ))
    };
    // Each value takes its type from its own place.
    for fine in [
        "items[0], items[1] = items[1], items[0]",
        "fox.mood, sky = .Calm, .Calm",
        "fox.speed, fox.small = 2, 255",
        "items[0], fox.name = pair()",
        "board[0], items[0] = 3, 4",
        "known[0], items[0] = 'b', 1",
        "(items[0], items[1]) = (items[1], items[0])",
        "items[0], fresh = 1, 'new'\n    stdout.print(fresh)",
    ] {
        assert_eq!(said(fine), Vec::<String>::new(), "{fine}");
    }
    for (line, refused) in [
        ("items[0], fixed[0] = 1, 2", "`fixed` isn't mut @ fixed[0]"),
        ("items[0], fox.name = fox.name, 'b'", "this should be an int, but this is a str @ fox.name"),
        ("items[0], items[1] = pair()", "this should be an int, but this is a str @ pair()"),
        ("fox.small, items[0] = 256, 1", "256 doesn't fit in u8 @ 256"),
        ("board[0], items[0] = 'a', 1", "`value` should be a float, but this is a str @ \"a\""),
        ("items[0], text[0] = 1, 'x'", "a `str` can't be changed in place @ text[0]"),
        ("known[0], items[0] = text, 1", "this should be a LiteralStr, but this is a str @ text"),
        (
            "items[0], items[1] = go(), 1",
            "this tuple would hold nothing: what it calls gives back nothing @ go()",
        ),
        ("items[0], items[1] = 1, 2, 3", "can't unpack 3 values into 2 names @ 1, 2, 3"),
        ("text, items[0] = 1, 2", "`text` holds a str, so it can't be given an int @ text"),
        ("gone[0], items[0] = 1, 2", "`gone` doesn't exist @ gone"),
        ("held.small, items[0] = 1, 2", "`held` is `shared`, so it's reached inside a `lock` @ held.small"),
    ] {
        assert_eq!(said(line), [refused], "{line}");
    }
}

/// A place found by what its own line has just set, and one place given two values, are refused.
/// One that only reads what's set after it, or how long a list is, isn't.
#[test]
fn a_place_isnt_found_by_what_its_line_sets_first() {
    let said = |line: &str| {
        problems(&format!(
            "struct Node:\n    at: int\n    items: list[int]\n\n    def last(self) -> int:\n        return self.at\n\n    def len(self) -> int:\n        return self.at\n\ndef same(n: int) -> int:\n    return n\n\n\
             def main(stdout: Stdout):\n    mut xs = [1, 0, 2]\n    mut ys = [0, 1, 2]\n    mut at = 0\n    mut node = Node(at=0, items=[1, 2])\n    mut nodes = [node]\n    mut grid = [[1, 2], [3, 4]]\n    {line}\n    stdout.print(xs, ys, at, node, nodes, grid)\n"
        ))
    };
    for (line, target, set) in [
        ("at, xs[at] = 1, 2", "xs[at]", "at"),
        ("at, xs[at + 1] = 1, 2", "xs[at + 1]", "at"),
        ("at, xs[same(at)] = 1, 2", "xs[same(at)]", "at"),
        ("at, nodes[at].at = 1, 2", "nodes[at].at", "at"),
        ("at, nodes[0].items[at] = 1, 2", "nodes[0].items[at]", "at"),
        ("xs[0], xs[xs[0]] = xs[xs[0]], xs[0]", "xs[xs[0]]", "xs[0]"),
        ("xs[at], ys[xs[at]] = 1, 2", "ys[xs[at]]", "xs[at]"),
        ("xs, xs[0] = [1, 2], 3", "xs[0]", "xs"),
        ("xs, ys[len(xs) - 1] = [1, 2], 3", "ys[len(xs) - 1]", "xs"),
        ("nodes[0], nodes[0].at = node, 3", "nodes[0].at", "nodes[0]"),
        ("node.at, node.items[node.at] = 1, 2", "node.items[node.at]", "node.at"),
        ("node.at, node.items[node.last()] = 1, 2", "node.items[node.last()]", "node.at"),
        ("ys[0], at, xs[at] = 1, 2, 0", "xs[at]", "at"),
        ("at, grid[at][0] = 1, 2", "grid[at][0]", "at"),
        ("at, xs[ys[at]] = 1, 2", "xs[ys[at]]", "at"),
        ("at, xs[ys.index(at) else 0] = 1, 2", "xs[...]", "at"),
        ("nodes, nodes[0].at = [node], 3", "nodes[0].at", "nodes"),
        ("node.at, xs[len(node)] = 1, 2", "xs[len(node)]", "node.at"),
    ] {
        let found = said(line);
        let message = format!("`{target}` is found after this line sets `{set}` @ ");
        assert!(
            found.len() == 1 && found.iter().all(|found| found.starts_with(&message)),
            "{line}: {found:?}"
        );
    }
    for line in [
        "xs[0], xs[0] = 1, 2",
        "node.at, node.at = 1, 2",
        "xs[at + 1], xs[at + 1] = 1, 2",
        "xs[-1], xs[-1] = 1, 2",
        "xs[at], ys[0], xs[at] = 1, 2, 3",
    ] {
        let found = said(line);
        assert!(found.len() == 1 && found.iter().all(|found| found.contains("twice")), "{line}: {found:?}");
    }
    for line in [
        "xs[at], at = 1, 2",
        "xs[xs[0]], xs[0] = xs[0], xs[xs[0]]",
        "xs[0], xs[1] = xs[1], xs[0]",
        "xs[at], xs[at + 1] = xs[at + 1], xs[at]",
        "xs[0], xs[len(xs) - 1] = xs[len(xs) - 1], xs[0]",
        "xs[0], ys[node.at] = 1, 2",
        "node.at, xs[at] = 1, 2",
        "node.at, node.items = 1, [2]",
        "node.at, node = 1, node",
        "nodes[0], nodes[at].at = node, 1",
        "xs[-1], xs[1] = xs[1], xs[-1]",
        "xs[at + 1], xs[at + 2] = 1, 2",
        "xs[-at], xs[~at] = 1, 2",
    ] {
        assert_eq!(said(line), Vec::<String>::new(), "{line}");
    }
}
