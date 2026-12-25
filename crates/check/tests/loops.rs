//! A collection can't change while a loop goes over it, in the loop's body or in anything the
//! body calls.

use crate::{dedent, helps, in_main_after, problems};

const TEAM: &str = "struct Team:
    names = list[str]()
    wins = 0

    def add(ref self, name: str):
        self.names.append(name)

    def win(ref self):
        self.wins += 1

def grow(ref names: list[str]):
    names.append(\"x\")
";

fn changes(body: &str) -> Vec<String> {
    in_main_after(
        TEAM,
        &format!(
            "mut names = [\"ash\", \"kit\"]\nmut team = Team()\nmut scores = {{\"a\": 1}}\n{body}stdout.print(names, team, scores)\n"
        ),
    )
}

#[test]
fn a_loop_can_change_what_it_doesnt_go_over() {
    let empty: [&str; 0] = [];
    assert_eq!(changes("for name in team.names:\n    team.win()\n"), empty);
    assert_eq!(changes("before = names\nfor name in before:\n    names.append(name)\n"), empty);
    assert_eq!(changes("for name in names[1:]:\n    names.append(name)\n"), empty);
    assert_eq!(
        changes("mut found = list[str]()\nfor name in names:\n    found.append(name)\nnames = found\n"),
        empty
    );
    assert_eq!(changes("for ref name in names:\n    name = name.upper()\n"), empty);
}

/// What a block names again is another thing than what the name is outside it, so a change to one
/// isn't a change to the other.
#[test]
fn a_name_used_again_in_a_block_is_another_name() {
    let empty: [&str; 0] = [];
    assert_eq!(changes("for ref names in names:\n    names = names.upper()\n"), empty);
    assert_eq!(changes("for ref names in parallel(names):\n    names = names.upper()\n"), empty);
    assert_eq!(changes("for names in names[1:]:\n    stdout.print(names.upper())\n"), empty);
    assert_eq!(changes("for scores, ref score in scores.items():\n    score += len(scores)\n"), empty);
    assert_eq!(changes("ref wins = team.wins\nfor wins in range(3):\n    team.win()\nwins += 1\n").len(), 1);
    // The outer one is still what's looped over, by whatever the item's called.
    assert_eq!(
        changes("for name in names:\n    for name in [name]:\n        names.append(name)\n"),
        ["you can't change `names` while looping over it @ names.append(name)"]
    );
    // Said by the name that's written.
    assert_eq!(
        changes("for names in [names]:\n    for name in names:\n        names.append(name)\n"),
        ["this `names` is a new name, which hides the `mut names` around it @ names"]
    );
}

/// A change to a name a block was given isn't one to a local outside of the same name, which
/// nothing may read after.
#[test]
fn a_change_to_a_name_used_again_isnt_lost() {
    let empty: [&str; 0] = [];
    let after = |body: &str| {
        changes(&format!(
            "mut count = 1\ncount += 1\nstdout.print(count)\nmut counts = [1, 2]\n{body}stdout.print(counts)\n"
        ))
    };
    assert_eq!(after("for ref count in counts:\n    count += 1\n"), empty);
    assert_eq!(after("ref count = counts[0]\ncount += 1\n"), empty);
    assert_eq!(after("match [counts[0]]:\n    case [count]: stdout.print(count)\n    case _: pass\n"), empty);
    assert_eq!(
        after("count = 5\nfor ref count in counts:\n    count += 1\n"),
        ["this change to `count` is lost: nothing reads `count` after this @ count = 5"]
    );
}

/// `for key, ref value in x.items()` goes over a dict or a `Table` held in a `mut` name, its
/// value changed where it is and its key as it is: the body can't change `x` itself, the key isn't
/// `ref`, and a list's positions are `enumerate`'s.
#[test]
fn a_ref_over_items_changes_only_the_values() {
    let program = "
        def main(stdout: Stdout):
            mut scores = {'x': 1}
            for key, ref score in scores.items():
                score += len(key)
            stdout.print(scores)
    ";
    assert_eq!(problems(program), Vec::<String>::new());
    let refused = "
        def main(stdout: Stdout):
            mut scores = {'x': 1}
            for key, ref score in scores.items():
                key += '!'
            kept = {'x': 1}
            for key, ref score in kept.items():
                score += 1
            mut xs = [1]
            for at, ref x in xs.items():
                x += 1
            stdout.print(scores, kept, xs)
    ";
    assert_eq!(
        problems(refused),
        [
            "`key` isn't `ref` @ key",
            "`kept` isn't mut @ kept",
            "`for key, ref value in x.items()` goes over a dict or a `Table`, but this is a list[int] @ xs",
        ]
    );
}

/// Each way a newcomer tries to change the structs a dict holds is pointed at `for key, ref value
/// in d.items():`, with the loop's own names where they say which is which, and a `for ref` that's
/// refused says nothing more of its body. Before, `.values()` had no help, a loop over the keys
/// was told of indexes, a plain loop's name got `for ref m in ...`, and `for ref m in monsters:`
/// went on to say an int has no field.
#[test]
fn changing_what_a_dict_holds_points_at_a_ref_over_its_items() {
    let program = |body: &str| {
        format!(
            "struct Monster:\n    health: int\n\ndef main(stdout: Stdout):\n    mut monsters = {{1: Monster(health=3)}}\n{body}    stdout.print(monsters)\n"
        )
    };
    let said = |body: &str| {
        let text = program(body);
        problems(&text)
            .into_iter()
            .zip(helps(&text))
            .map(|(problem, help)| format!("{problem}: {help}"))
            .collect::<Vec<_>>()
    };
    assert_eq!(
        said("    for ref m in monsters.values():\n        m.health -= 1\n"),
        [
            "`for ref` can't change what `.values()` gives: each is a copy @ monsters.values(): change each value where it is with `for key, ref m in monsters.items():`"
        ]
    );
    assert_eq!(
        said("    for ref id in monsters.keys():\n        id += 1\n"),
        [
            "`for ref` can't go over a dict's keys: they're what find its values, so they can't change where they are @ monsters.keys(): change each value where it is with `for key, ref value in monsters.items():`"
        ]
    );
    assert_eq!(
        said("    for ref m in monsters:\n        m.health -= 1\n"),
        [
            "`for ref` can't go over a dict: its keys are what find its values, so they can't change where they are @ monsters: change each value where it is with `for key, ref m in monsters.items():`"
        ]
    );
    assert_eq!(
        said("    for id in monsters.keys():\n        monsters[id].health = 2\n"),
        [
            "you can't change `monsters` while looping over it @ monsters[id].health: change each value where it is with `for id, ref value in monsters.items():`"
        ]
    );
    assert_eq!(
        said("    for id, m in monsters.items():\n        m.health -= 1\n"),
        [
            "`m` isn't `ref` @ m.health: loop with `for id, ref m in monsters.items():` to change each item where it is"
        ]
    );
    assert_eq!(
        said("    for m in monsters.values():\n        m.health -= 1\n"),
        [
            "`m` isn't `ref` @ m.health: loop with `for key, ref m in monsters.items():` to change each item where it is"
        ]
    );
    let names = |body: &str| {
        helps(&format!("def main(stdout: Stdout):\n    mut names = [\"a\"]\n{body}    stdout.print(names)\n"))
    };
    assert_eq!(
        names("    for name in names:\n        name = name.upper()\n"),
        ["loop with `for ref name in names:` to change each item where it is"]
    );
    assert_eq!(
        names("    for at, name in enumerate(names):\n        name = name.upper()\n"),
        ["loop with `for at, ref name in enumerate(names):` to change each item where it is"]
    );
}

/// A `_` key in `for _, ref value in x.items()` throws the key away, over a dict or a `Table`,
/// checked as written and as it's written in to run. Before, the loop was written in with `_` as
/// the key it reads, which stopped with an internal error.
#[test]
fn a_ref_over_items_can_throw_its_key_away() {
    let program = "
        from std.collections import Table

        struct Unit:
            health: int

        def main(stdout: Stdout):
            mut healths = {1: 3, 2: 9}
            for _, ref health in healths.items():
                health -= 1
            mut units = Table[Unit]()
            _ = units.add(Unit(health=1))
            for _, ref unit in units.items():
                unit.health += 1
            stdout.print(healths, units)
    ";
    assert_eq!(problems(program), Vec::<String>::new());
    let mut module = fennec_syntax::parse(&dedent(program)).unwrap();
    let to_run: Vec<String> = fennec_check::check_to_run(&mut module)
        .err()
        .unwrap_or_default()
        .into_iter()
        .map(|problem| problem.message)
        .collect();
    assert_eq!(to_run, Vec::<String>::new());
}

/// A dict's keys and a set's items are what find them, so `for ref` can't change them where they
/// are: it's refused, saying what to write. Over a list, it changes each item.
#[test]
fn for_ref_over_a_dict_or_a_set_is_refused() {
    let program = "
        def main(stdout: Stdout):
            mut scores = {1: 10, 2: 20}
            for ref key in scores:
                key += 10
            mut seen = {1, 2}
            for ref item in seen:
                item += 1
            mut kept = [1, 2]
            for ref number in kept:
                number += 1
            stdout.print(scores, seen, kept)
    ";
    assert_eq!(
        problems(program),
        [
            "`for ref` can't go over a dict: its keys are what find its values, so they can't change where they are @ scores",
            "`for ref` can't go over a set: its items are what it holds them by, so they can't change where they are @ seen",
        ]
    );
}

#[test]
fn a_loop_cant_change_what_it_goes_over() {
    let changed =
        |shown: &str, at: &str| vec![format!("you can't change `{shown}` while looping over it @ {at}")];
    assert_eq!(
        changes("for name in names:\n    names.append(name)\n"),
        changed("names", "names.append(name)")
    );
    assert_eq!(
        changes("for at, name in enumerate(names):\n    names[at] = name.upper()\n"),
        changed("names", "names[at]")
    );
    assert_eq!(changes("for name in names:\n    grow(ref names)\n"), changed("names", "names"));
    assert_eq!(
        changes("for name in team.names:\n    team.add(name)\n"),
        changed("team.names", "team.add(name)")
    );
    assert_eq!(
        changes("for key in scores.keys():\n    _ = scores.pop(key)\n"),
        changed("scores", "scores.pop(key)")
    );
    assert_eq!(
        changes(
            "for name in names:\n    if name == \"ash\":\n        for other in names:\n            names.discard(other)\n"
        ),
        [
            "you can't change `names` while looping over it @ names.discard(other)",
            "you can't change `names` while looping over it @ names.discard(other)",
        ]
    );
    // A list's methods written in std, as `extend`, change it too.
    assert_eq!(
        changes("for name in names:\n    names.extend([name])\n"),
        changed("names", "names.extend([name])")
    );
    assert_eq!(
        helps(&format!(
            "{TEAM}\ndef main(stdout: Stdout):\n    mut names = [\"ash\"]\n    for name in names:\n        names.append(name)\n"
        )),
        [
            "a loop can't change what it walks: loop over a copy, as `for name in list(names):`, or collect the changes and make them after the loop"
        ]
    );
    // A change to an item is one `for ref` makes, so that's the help.
    assert_eq!(
        helps(&format!(
            "{TEAM}\ndef main(stdout: Stdout):\n    mut names = [\"ash\"]\n    for name in names:\n        names[0] = name\n"
        )),
        ["use `for ref`, or loop over indexes"]
    );
}

/// A type's own `[]=` changes what it writes to, so an item given through it changes the field a
/// loop goes over, though one is reached by an index and the other by a name.
#[test]
fn an_item_given_through_a_types_own_index_changes_what_a_loop_goes_over() {
    let shelf = "struct Shelf:
    items: list[int]
    given = 0

    def [](self, at: int) -> int:
        return self.items[at]

    def []=(ref self, at: int, value: int):
        self.items.append(at + value)
        self.given += 1

def grown(ref shelf: Shelf):
    shelf[0] = 5
";
    for change in ["shelf[0] = 5", "grown(ref shelf)"] {
        let body = format!(
            "mut shelf = Shelf([1, 2])\nfor ref item in shelf.items:\n    item += 1\n    {change}\nstdout.print(shelf)\n"
        );
        let said = if change.starts_with("grown") { "shelf" } else { "shelf[0]" };
        assert_eq!(
            in_main_after(shelf, &body),
            [format!("you can't change `shelf.items` while looping over it @ {said}")]
        );
    }
}

/// A function that gives its `ref` parameter a new value changes the place it's given, as one that
/// appends to it does. It wasn't seen to, and the loop read items changed under it.
#[test]
fn a_function_giving_its_place_a_new_value_changes_what_a_loop_goes_over() {
    let gives = "def keep(ref place: str, value: str):\n    place = value\n\n\
                 def louder(ref place: str):\n    place += \"!\"\n\n\
                 def reset(ref items: list[str]):\n    items = [\"z\"]\n\n\
                 def both(ref items: list[str]):\n    louder(ref items[0])\n\n";
    let empty: [&str; 0] = [];
    let start = "mut names = [\"a\", \"b\"]\nmut other = \"c\"\n";
    let said = |at: &str| [format!("you can't change `names` while looping over it @ {at}")];
    let main = |body: &str| in_main_after(gives, &format!("{start}{body}stdout.print(names, other)\n"));
    assert_eq!(main("for name in names:\n    keep(ref names[1], name)\n"), said("names[1]"));
    assert_eq!(main("for name in names:\n    louder(ref names[0])\n"), said("names[0]"));
    assert_eq!(main("for name in names:\n    reset(ref names)\n"), said("names"));
    assert_eq!(main("for ref name in names:\n    both(ref names)\n    name += \"?\"\n"), said("names"));
    assert_eq!(main("for name in names:\n    keep(ref other, name)\n"), empty);
    // A `ref` name's place, and a `ref` loop's own list given a new value.
    assert_eq!(
        main("ref first = names[0]\nreset(ref names)\nfirst += \"!\"\n"),
        ["this changes `names` while `first` is a `ref` to `names[0]` @ names"]
    );
    assert_eq!(main("for ref name in names:\n    names = [\"d\"]\n    name += \"!\"\n"), said("names"));
    assert_eq!(main("for name in names:\n    names = [name]\n"), empty);
}

/// `ref first = names[0]` has its place to itself from the `ref` to the last line that uses it:
/// nothing else may change what it's in, and it's one `ref` into it at a time. Reads are fine,
/// and so is a change once its last use is past, or to another field.
#[test]
fn a_local_ref_has_its_place_to_itself_while_its_in_use() {
    let empty: [&str; 0] = [];
    assert_eq!(changes("ref first = names[0]\nfirst = first.upper()\nnames.append(\"z\")\n"), empty);
    assert_eq!(changes("ref first = names[0]\nfirst += names[1]\n"), empty);
    assert_eq!(changes("ref wins = team.wins\nteam.names.append(\"z\")\nwins += 1\n"), empty);
    assert_eq!(
        changes("ref first = names[0]\nnames.append(\"z\")\nfirst += \"!\"\n"),
        vec!["this changes `names` while `first` is a `ref` to `names[0]` @ names.append(\"z\")"]
    );
    assert_eq!(
        changes("ref first = names[0]\nif first == \"ash\":\n    grow(ref names)\nfirst += \"!\"\n"),
        vec!["this changes `names` while `first` is a `ref` to `names[0]` @ names"]
    );
    assert_eq!(
        changes("ref first = names[0]\nref second = names[1]\nfirst += second\n"),
        vec!["`second` is a second `ref` into `names[...]` while `first` is still in use @ names[1]"]
    );
    assert_eq!(
        changes("for name in names:\n    ref first = names[0]\n    first += name\n"),
        vec!["you can't change `names` while looping over it @ names[0]"]
    );
}

/// Giving the name a local `ref`'s place is in a new value changes the place as much as emptying
/// it does: the `ref` would write into the new value, a list, a dict or a struct (fennec#2828).
/// Once the `ref`'s last use is past, it's fine.
#[test]
fn a_local_ref_s_name_isn_t_given_a_new_value_while_its_in_use() {
    let empty: [&str; 0] = [];
    assert_eq!(
        changes("ref first = names[0]\nnames = [\"bo\", \"cy\"]\nfirst += \"!\"\n"),
        vec!["this changes `names` while `first` is a `ref` to `names[0]` @ names"]
    );
    assert_eq!(
        changes("ref wins = team.wins\nteam = Team()\nwins += 1\n"),
        vec!["this changes `team` while `wins` is a `ref` to `team.wins` @ team"]
    );
    assert_eq!(
        changes("ref score = scores[\"a\"]\nif score > 0:\n    scores = {\"b\": 2}\nscore += 1\n"),
        vec!["this changes `scores` while `score` is a `ref` to `scores[\"a\"]` @ scores"]
    );
    assert_eq!(changes("ref first = names[0]\nfirst += \"!\"\nnames = [\"bo\"]\n"), empty);
}

#[test]
fn writing_through_a_collection_changes_it_for_a_loop_over_it() {
    let problem = ["you can't change `names` while looping over it @ names"];
    for body in [
        "for ref name in names:\n    for ref other in names:\n        other += name\n",
        "for name in names:\n    for ref other in names:\n        other += name\n",
        "for ref name in names:\n    if name == \"a\":\n        for ref other in names:\n            other += name\n",
    ] {
        assert_eq!(changes(body), problem, "{body}");
    }
}

#[test]
fn a_function_that_writes_through_a_collection_changes_it() {
    let writes = "def shout(ref items: list[str]):\n    for ref item in items:\n        item = item.upper()\n\n\
                  def twice(ref items: list[str]):\n    shout(ref items)\n\n";
    let problem = ["you can't change `names` while looping over it @ names"];
    for call in ["shout", "twice"] {
        let body = format!("mut names = [\"a\"]\nfor name in names:\n    {call}(ref names)\n");
        assert_eq!(in_main_after(writes, &body), problem, "{call}");
    }
}

#[test]
fn a_nested_for_mut_over_something_else_is_fine() {
    let empty: [&str; 0] = [];
    let body =
        "mut grid = [[1, 2], [3]]\nfor ref row in grid:\n    for ref cell in row:\n        cell += 1\n";
    assert_eq!(in_main_after("", body), empty);
    let body = "mut xs = [1]\nmut ys = [2]\nfor ref x in xs:\n    for ref y in ys:\n        y += x\n";
    assert_eq!(in_main_after("", body), empty);
    let body = "mut xs = [1]\nfor ref x in xs:\n    x += 1\nfor ref x in xs:\n    x += 1\n";
    assert_eq!(in_main_after("", body), empty);
}

#[test]
fn a_for_mut_over_an_id_map_locks_it_too() {
    let body = "mut units = Table[int]()\nfor ref unit in units:\n    for ref other in units:\n        other += unit\n";
    assert_eq!(
        in_main_after("from std.collections import Table\n\n", body),
        ["you can't change `units` while looping over it @ units"]
    );
}

#[test]
fn a_for_mut_isnt_told_to_loop_over_a_copy() {
    let help = helps(
        "def main(stdout: Stdout):\n    mut xs = [1]\n    for ref x in xs:\n        for ref y in xs:\n            y += x\n",
    );
    assert_eq!(help, ["loop over indexes, or collect the changes and make them after the loop"]);
}

const PLACES: &str = "struct Spot:
    x = 0

struct Unit:
    position = Spot()
    home = Spot()
    spots = list[Spot]()

    def absorb(ref self, ref other: Unit):
        self.position.x += other.position.x

    def look(self, ref at: Spot):
        at.x = self.position.x

    def keep(ref self, spot: Spot):
        self.spots.append(spot)

def bump(ref first: Spot, ref second: Spot):
    first.x += 1
    second.x += 1

def read(ref first: Spot, second: Spot):
    first.x = second.x

def fill(ref spots: list[Spot], spot: Spot):
    spots.append(spot)

def more(ref spots: list[Spot], count: int):
    spots.append(Spot(x=count))
";

fn given(body: &str) -> Vec<String> {
    in_main_after(
        PLACES,
        &format!(
            "mut unit = Unit()\nmut units = [Unit()]\nmut spots = [Spot()]\nmut i = 0\nmut j = 0\n{body}"
        ),
    )
}

#[test]
fn one_place_cant_be_given_as_mut_with_anything_that_reaches_it() {
    let cases: [(&str, &str); 8] = [
        ("bump(ref unit.position, ref unit.position)", "`ref unit.position` and `ref unit.position` overlap"),
        ("bump(ref spots[i], ref spots[j])", "`ref spots[i]` and `ref spots[j]` overlap"),
        ("bump(ref spots[0], ref spots[0])", "`ref spots[0]` and `ref spots[0]` overlap"),
        ("read(ref unit.position, unit.position)", "`ref unit.position` and `unit.position` overlap"),
        ("fill(ref spots, spots[i])", "`ref spots` and `spots[i]` overlap"),
        ("fill(ref unit.spots, unit.spots[i + 1])", "`ref unit.spots` and `unit.spots[i + 1]` overlap"),
        ("unit.absorb(ref unit)", "`ref unit` overlaps `unit`, which this method is called on"),
        (
            "unit.look(ref unit.position)",
            "`ref unit.position` overlaps `unit`, which this method is called on",
        ),
    ];
    for (call, said) in cases {
        let found = given(&format!("{call}\nstdout.print(unit.position.x, len(spots))\n"));
        let messages: Vec<&str> = found.iter().filter_map(|one| one.split(" @ ").next()).collect();
        assert_eq!(messages, [said], "{call}");
    }
}

#[test]
fn a_ref_self_method_needs_its_value_to_itself() {
    let types = "struct Bag:\n    name = \"\"\n    size = 0\n    items = list[int]()\n\n    def absorb(ref self, other: Bag):\n        self.size += other.size\n\n    def grab(ref self, more: list[int]):\n        self.items.append(len(more))\n\n    def rename(ref self, name: str):\n        self.name = name\n\n    def grow(ref self, by: int):\n        self.size += by\n\n    def has(self, other: Bag) -> bool:\n        return self.size == other.size\n";
    let cases: [(&str, &[&str]); 8] = [
        ("bag.absorb(bag)", &["`bag` overlaps `bag`, which this method changes"]),
        ("bag.grab(bag.items)", &["`bag.items` overlaps `bag`, which this method changes"]),
        ("bag.rename(bag.name)", &["`bag.name` overlaps `bag`, which this method changes"]),
        ("bags[i].absorb(bags[j])", &["`bags[j]` overlaps `bags[i]`, which this method changes"]),
        ("bag.grow(bag.size)", &[]),
        ("held = bag\nbag.absorb(held)", &[]),
        ("bags[0].absorb(bags[1])", &[]),
        ("stdout.print(bag.has(bag))", &[]),
    ];
    for (call, said) in cases {
        let body = format!(
            "mut bag = Bag()\nmut bags = [Bag(), Bag()]\ni = 0\nj = 1\n{call}\nstdout.print(bag.size, len(bags), i, j)\n"
        );
        let found = in_main_after(types, &body);
        let messages: Vec<&str> = found.iter().filter_map(|one| one.split(" @ ").next()).collect();
        assert_eq!(messages, said, "{call}");
    }
}

#[test]
fn a_mut_argument_cant_change_what_picks_another_arguments_place() {
    let spot = "def step(ref at: int, spot: Spot):\n    at += spot.x\n\ndef walk(ref spot: Spot, ref at: int):\n    at += spot.x\n\n";
    let types = format!("{PLACES}\n{spot}");
    let cases: [(&str, &str); 3] = [
        ("step(ref i, spots[i])", "`ref i` changes what picks `spots[i]`"),
        ("walk(ref spots[i], ref i)", "`ref i` changes what picks `spots[i]`"),
        ("walk(ref spots[i + 1], ref i)", "`ref i` changes what picks `spots[i + 1]`"),
    ];
    for (call, said) in cases {
        let body = format!(
            "mut unit = Unit()\nmut units = [Unit()]\nmut spots = [Spot()]\nmut i = 0\nmut j = 0\n{call}\nstdout.print(unit.position.x, len(spots), len(units), i, j)\n"
        );
        let found = in_main_after(&types, &body);
        let messages: Vec<&str> = found.iter().filter_map(|one| one.split(" @ ").next()).collect();
        assert_eq!(messages, [said], "{call}");
    }
    let moved = "struct Mover:\n    x = 0\n\n    def shift(ref self, ref at: int):\n        at += self.x\n";
    let found = in_main_after(
        moved,
        "mut movers = [Mover()]\nmut at = 0\nmovers[at].shift(ref at)\nstdout.print(len(movers), at)\n",
    );
    let messages: Vec<&str> = found.iter().filter_map(|one| one.split(" @ ").next()).collect();
    assert_eq!(messages, ["`ref at` changes what picks `movers[at]`"]);
    // An index that isn't changed is fine, and so is a name changed that picks nothing here.
    let empty: [&str; 0] = [];
    let fine = "mut movers = [Mover()]\nmut at = 0\nmut other = 0\nmovers[at].shift(ref other)\nstdout.print(len(movers), at, other)\n";
    assert_eq!(in_main_after(moved, fine), empty);
}

/// A pool whose methods change one field each, for an argument changing what its call changes.
const POOL: &str = "def push(ref items: list[int], value: int):
    items.append(value)

struct Pool:
    items = list[int]()
    spare = list[int]()

    def grow(ref self) -> int:
        self.items.append(9)
        return len(self.items)

    def take(ref self) -> int:
        self.spare.append(1)
        return len(self.spare)

struct Holder:
    pool = Pool()
";

#[test]
fn an_argument_cant_change_what_its_call_changes() {
    let said = "this changes `holder.pool.items`, which the call it's passed to changes too";
    let cases = [
        ("holder.pool.items.append(holder.pool.grow())", said, "holder.pool.grow()"),
        ("push(ref holder.pool.items, holder.pool.grow())", said, "holder.pool.grow()"),
        ("holder.pool.items.append(holder.pool.items.pop() else 0)", said, "holder.pool.items.pop()"),
    ];
    for (call, message, at) in cases {
        let body = format!("mut holder = Holder()\n{call}\nstdout.print(holder.pool.items)\n");
        assert_eq!(in_main_after(POOL, &body), [format!("{message} @ {at}")], "{call}");
    }
    let empty: [&str; 0] = [];
    for call in [
        "holder.pool.items.append(len(holder.pool.items))",
        "holder.pool.items.append(holder.pool.take())",
        "push(ref holder.pool.items, holder.pool.take())",
        "holder.pool.spare.append(holder.pool.grow())",
        "mut lists = [[1], [2]]\nlists[0].append(lists[1].pop() else 0)\nstdout.print(lists)",
    ] {
        let body = format!("mut holder = Holder()\n{call}\nstdout.print(holder.pool.items)\n");
        assert_eq!(in_main_after(POOL, &body), empty, "{call}");
    }
}

const SOURCES: &str = "\
interface Source:
    def word(ref self) -> str

struct Book:
    names = [\"a\"]
    count = 0

    def word(ref self) -> str:
        self.count += 1
        return str(self.count)

struct Bad:
    names = [\"b\"]

    def word(ref self) -> str:
        self.names = []
        return \"bad\"

struct Desk[S: Source]:
    held: S
    log = [\"l\"]

    def work(ref self) -> str: return self.held.word()

def asked[S: Source](ref source: S) -> str: return source.word()
def twice[S: Source](ref source: S) -> str: return asked(ref source) + asked(ref source)
def inside[S: Source](ref desk: Desk[S]) -> str: return desk.held.word()
def any_word(ref source: Book | Bad) -> str: return source.word()
def first_word[S: Source](ref sources: list[S]) -> str: return sources[0].word()
def paired[S: Source](ref pair: (S, int)) -> str: return pair[0].word()

def maybe_word[S: Source](ref source: S?) -> str:
    if source is not None: return source.word()
    return \"\"

struct Shop[S: Source]:
    desk: Desk[S]?

    def word(ref self) -> str:
        if self.desk is not None: return self.desk.held.word()
        return \"\"

def shopped[S: Source](ref shop: Shop[S]) -> str:
    if shop.desk is not None: return shop.desk.held.word()
    return \"\"
";

/// What an interface's method changes is what the method of the type given there does, however
/// many functions it's handed on through, and a union's is what any of its members' does.
#[test]
fn an_argument_cant_change_what_its_call_changes_through_an_interface() {
    let start = "mut book = Book()\nmut bad = Bad()\nmut desk = Desk(Book())\nmut worse = Desk(Bad())\nmut any: Book | Bad = Bad()\nmut books = [Book()]\nmut bads = [Bad()]\n\
                 mut maybe: Bad? = Bad()\nmut some: Book? = Book()\nmut pair = (Bad(), 1)\n\
                 mut shop = Shop(Desk(Book()))\nmut shut = Shop(Desk(Bad()))\n";
    let told = |call: &str| {
        let body = format!(
            "{start}{call}\nstdout.print(book, bad, desk, worse, any, books, bads, maybe, some, pair, shop, shut)\n"
        );
        in_main_after(SOURCES, &body)
    };
    for (call, changed, at) in [
        ("bad.names.append(asked(ref bad))", "bad.names", "asked(ref bad)"),
        ("bad.names.append(twice(ref bad))", "bad.names", "twice(ref bad)"),
        ("worse.held.names.append(worse.work())", "worse.held.names", "worse.work()"),
        ("worse.held.names.append(inside(ref worse))", "worse.held.names", "inside(ref worse)"),
        ("bads[0].names.append(first_word(ref bads))", "bads[...].names", "first_word(ref bads)"),
        ("if any is Bad: any.names.append(any_word(ref any))", "any.names", "any_word(ref any)"),
        (
            "if maybe is not None: maybe.names.append(maybe_word(ref maybe))",
            "maybe.names",
            "maybe_word(ref maybe)",
        ),
        ("pair[0].names.append(paired(ref pair))", "pair[...].names", "paired(ref pair)"),
        (
            "if shut.desk is not None: shut.desk.held.names.append(shopped(ref shut))",
            "shut.desk.held.names",
            "shopped(ref shut)",
        ),
    ] {
        let said = format!("this changes `{changed}`, which the call it's passed to changes too @ {at}");
        assert_eq!(told(call), [said], "{call}");
    }
    // One that may be None again after a round is still what its member is.
    let looped = "if maybe is not None:\n    for name in maybe.names:\n        stdout.print(name, maybe_word(ref maybe))";
    assert_eq!(told(looped), ["you can't change `maybe.names` while looping over it @ maybe"]);
    let empty: [&str; 0] = [];
    for call in [
        "book.names.append(asked(ref book))",
        "book.names.append(twice(ref book))",
        "desk.held.names.append(desk.work())",
        "desk.held.names.append(inside(ref desk))",
        "worse.log.append(worse.work())",
        "books[0].names.append(first_word(ref books))",
        "if some is not None: some.names.append(maybe_word(ref some))",
        "if some is not None:\n    for name in some.names:\n        stdout.print(name, maybe_word(ref some))",
        "if shop.desk is not None: shop.desk.held.names.append(shopped(ref shop))",
    ] {
        assert_eq!(told(call), empty, "{call}");
    }
}

/// Two `ref`s into one collection overlap however they're written, `spots[0]` and `spots[1]` too:
/// each has its place to itself.
#[test]
fn two_refs_into_one_collection_overlap_however_theyre_written() {
    for (call, said) in [
        ("bump(ref spots[0], ref spots[1])", "`ref spots[0]` and `ref spots[1]` overlap"),
        (
            "bump(ref units[0].spots[1], ref units[0].spots[2])",
            "`ref units[0].spots[1]` and `ref units[0].spots[2]` overlap",
        ),
        (
            "bump(ref units[0].position, ref units[1].position)",
            "`ref units[0].position` and `ref units[1].position` overlap",
        ),
        ("bump(ref spots[0], ref spots[-1])", "`ref spots[0]` and `ref spots[-1]` overlap"),
        ("bump(ref spots[0], ref spots[i])", "`ref spots[0]` and `ref spots[i]` overlap"),
        ("bump(ref spots[i], ref spots[i + 1])", "`ref spots[i]` and `ref spots[i + 1]` overlap"),
    ] {
        let found = given(&format!("{call}\nstdout.print(unit.position.x, len(spots))\n"));
        let messages: Vec<&str> = found.iter().filter_map(|one| one.split(" @ ").next()).collect();
        assert_eq!(messages, [said], "{call}");
    }
}

#[test]
fn different_places_can_be_given_as_mut_together() {
    let empty: [&str; 0] = [];
    for call in [
        "bump(ref unit.position, ref unit.home)",
        "bump(ref units[i].position, ref units[j].home)",
        // A value read from a different item, as written, can't be the one a `ref` changes.
        "read(ref spots[0], spots[1])",
        "read(ref unit.position, unit.home)",
        "unit.absorb(ref units[0])",
        "units[i].look(ref unit.home)",
        // What's worked out from a place is a value of its own.
        "more(ref spots, len(spots))",
        "other = spots[j]\nread(ref spots[i], other)",
        // A method keeping what it reads from its own value isn't given it as `mut`.
        "unit.keep(unit.position)",
    ] {
        assert_eq!(given(&format!("{call}\nstdout.print(unit.position.x, len(spots))\n")), empty, "{call}");
    }
}

#[test]
fn overlapping_arguments_are_found_wherever_the_call_is() {
    for body in [
        "if i == 0:\n    bump(ref spots[i], ref spots[j])\n",
        "for k in range(2):\n    i = k\n    bump(ref spots[i], ref spots[j])\n",
        "x = match i:\n    case 0:\n        bump(ref spots[i], ref spots[j])\n        1\n    case _:\n        2\nstdout.print(x)\n",
        "def inner(ref spots: list[Spot]):\n    bump(ref spots[0], ref spots[0])\ninner(ref spots)\n",
    ] {
        let said = given(body);
        assert_eq!(said.len(), 1, "{body}: {said:?}");
        assert!(said.iter().all(|one| one.contains(" overlap @ ")), "{body}: {said:?}");
    }
}

/// Each way of reaching one thing twice while a call changes it, `f(ref xs[i], ref xs[j])`,
/// `f(ref x, ref x)`, `bag.grab(bag.items)` and an argument that changes what its call changes,
/// says the same rule first, then its own fix, so they read as one rule.
#[test]
fn every_way_in_twice_says_the_same_rule() {
    let rule = "a call has to be the only way to reach what it changes: ";
    let program = "struct Bag:
    items: list[int]

    def grab(ref self, items: list[int]):
        self.items.append(len(items))

def both(ref a: int, ref b: int):
    a += b

def add(ref xs: list[int], n: int):
    xs.append(n)

def main(stdout: Stdout):
    mut xs = [1, 2]
    mut bag = Bag(items=[])
    i = 0
    j = 1
    both(ref xs[i], ref xs[j])
    both(ref xs[0], ref xs[0])
    bag.grab(bag.items)
    add(ref bag.items, bag.items.pop() else 0)
    stdout.print(xs, bag.items)
";
    let said = helps(program);
    assert_eq!(said.len(), 4, "{said:?}");
    assert!(said.iter().all(|help| help.starts_with(rule)), "{said:?}");
}

/// A function that changes a tree and calls itself on what's under it changes places without end,
/// `node.name`, `node.kids[...].name`, `node.kids[...].kids[...].name` and so on. The checker named
/// each, for good: it never finished. It's checked for one function, for two that call each other
/// and for a node with several fields to go down, and what they change is still known.
#[test]
fn a_function_that_goes_down_a_tree_is_checked() {
    let tree = "struct Node:
    name = ''
    names = list[str]()
    kids = list[Node]()
    left = list[Node]()
    right = list[Node]()

def grow(ref node: Node):
    node.name += '!'
    if len(node.kids) > 0: grow(ref node.kids[0])

def even(ref node: Node, depth: int):
    node.names.append(f'{depth}')
    for i in range(len(node.kids)): odd(ref node.kids[i], depth + 1)

def odd(ref node: Node, depth: int):
    if len(node.kids) > 0: even(ref node.kids[-1], depth + 1)

def both(ref node: Node):
    node.name = 'seen'
    if len(node.left) > 0: both(ref node.left[0])
    if len(node.right) > 0: both(ref node.right[0])
";
    let found = |body: &str| in_main_after(tree, &format!("mut top = Node()\n{body}stdout.print(top)\n"));
    let empty: [&str; 0] = [];
    assert_eq!(found("grow(ref top)\neven(ref top, 0)\nboth(ref top)\n"), empty);
    assert_eq!(found("for name in top.names:\n    grow(ref top)\n    both(ref top)\n"), empty);
    assert_eq!(found("for kid in top.left:\n    grow(ref top)\n"), empty);
    assert_eq!(found("for name in top.names:\n    even(ref top, 0)\n").len(), 1);
    assert_eq!(found("for kid in top.kids:\n    grow(ref top)\n").len(), 1);
    assert_eq!(found("for kid in top.right:\n    both(ref top)\n").len(), 1);
    assert_eq!(found("for kid in top.kids:\n    odd(ref top, 0)\n").len(), 1);
}

/// A `break` in what a loop goes over, or in its condition, is for the loop around it, so with none
/// it's refused as any other outside a loop is. It was let through, and then said to be something
/// that isn't built yet.
#[test]
fn a_way_out_in_a_loops_own_line_needs_a_loop_around_it() {
    let before = "def first(items: list[int]) -> int?:\n    return items[0] if len(items) > 0 else None\n";
    let found = |body: &str| in_main_after(before, &format!("mut items = [1, 2]\n{body}"));
    let refused = ["`break` is only for leaving a loop, and this isn't in one @ break"];
    let empty: [&str; 0] = [];
    assert_eq!(found("for n in range(first(items) else break):\n    stdout.print(n)\n"), refused);
    assert_eq!(found("while (first(items) else break) > 0:\n    items = items[1:]\n"), refused);
    let rows = "mut rows = [[1], [2]]\nfor ref n in rows[(first(items) else break)]:\n    n += 1\nstdout.print(rows)\n";
    assert_eq!(found(rows), refused);
    let inside =
        "for _ in range(2):\n    for n in range(first(items) else break):\n        stdout.print(n)\n";
    assert_eq!(found(inside), empty);
    assert_eq!(found("for n in items:\n    stdout.print(first(items) else break)\n    items = [n]\n"), empty);
}

/// A block written in a line, as a `match`'s cases and an `except`'s are, and a `with` source's
/// cleanup were passed over: a list grown while it was looped over there went unsaid, or stopped
/// the compiler once the source was written in.
#[test]
fn a_loop_in_a_case_or_a_cleanup_keeps_what_its_over() {
    let said = ["you can't change `items` while looping over it @ items.append(item)"];
    let grown = "for item in items: items.append(item)";
    for body in [
        format!("match len(items):\n        case _:\n            {grown}"),
        format!(
            "total = match len(items):\n        case _:\n            {grown}\n            4\n    assert total > 0"
        ),
        format!(
            "total = int.parse(\"x\") except why:\n        {grown}\n        len(str(why))\n    assert total > 0"
        ),
    ] {
        let program = format!("def main():\n    mut items = [1]\n    {body}\n    assert len(items) > 0\n");
        assert_eq!(problems(&program), said, "{program}");
    }
    let source = format!(
        "def given() -> with int:\n    mut items = [1]\n    lend 1 except:\n        {grown}\n        assert len(items) > 0\n\ndef main():\n    with given() as one: assert one == 1\n"
    );
    assert_eq!(problems(&source), said);
}

/// A loop in a `with` source's `except:` block is held to the same.
#[test]
fn a_loop_in_a_lends_except_block_cant_change_what_it_goes_over() {
    let program = "def opening(stdout: Stdout) -> with int:\n    mut names = [\"ash\"]\n    lend 1 except:\n        for name in names:\n            names.append(name)\n        stdout.print(names)\n\ndef main(stdout: Stdout):\n    with opening(stdout) as n: stdout.print(n)\n";
    assert_eq!(problems(program), ["you can't change `names` while looping over it @ names.append(name)"]);
}
