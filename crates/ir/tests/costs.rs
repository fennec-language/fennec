//! What may copy or allocate, found from lowered programs.

use fennec_ir::{Cost, Finding, Shared, costs, is_copy_of, lower, shown_name};

fn found(source: &str) -> Result<Vec<Finding>, String> {
    let mut module = fennec_syntax::parse(source).map_err(|problem| problem.message)?;
    let checked = fennec_check::check_and_resolve(&mut module).map_err(|problems| format!("{problems:?}"))?;
    let program = lower(&module, &checked);
    if program.not_lowered.is_empty() {
        Ok(costs(&program))
    } else {
        Err(format!("{:?}", program.not_lowered))
    }
}

/// The copies found, as messages.
fn copies(source: &str) -> Result<Vec<String>, String> {
    let found = found(source)?;
    Ok(found
        .iter()
        .filter(|finding| matches!(finding.cost, Cost::Copy { .. }))
        .map(Finding::message)
        .collect())
}

/// The allocations found, as (message, loops).
fn allocations(source: &str) -> Result<Vec<(String, usize)>, String> {
    let found = found(source)?;
    let allocating = found.iter().filter(|finding| matches!(finding.cost, Cost::Allocation { .. }));
    Ok(allocating.map(|finding| (finding.message(), finding.loops)).collect())
}

#[test]
fn changing_a_value_something_else_still_reads_may_copy_it() {
    let source = "def f(n: int) -> int:\n    mut xs = [n]\n    snapshot = xs\n    xs.append(1)\n    return len(snapshot) + len(xs)\n";
    assert_eq!(
        copies(source).unwrap(),
        ["`xs` is copied here, since `snapshot` still holds it and is used again"]
    );
}

#[test]
fn nothing_is_copied_when_the_other_holder_is_never_read_again() {
    let source = "def f(n: int) -> int:\n    mut xs = [n]\n    snapshot = xs\n    n2 = len(snapshot)\n    \
                  xs.append(n2)\n    return len(xs)\n";
    assert_eq!(copies(source).unwrap(), Vec::<String>::new());
}

#[test]
fn a_value_is_copied_once_then_has_its_own_buffer() {
    let source = "def f(n: int) -> int:\n    mut xs = [n]\n    snapshot = xs\n    xs.append(1)\n    \
                  xs.append(2)\n    return len(snapshot) + len(xs)\n";
    assert_eq!(copies(source).unwrap().len(), 1);
}

#[test]
fn changing_ones_own_copy_of_a_parameter_copies_what_the_caller_holds() {
    let source =
        "def f(items: list[int]) -> int:\n    mut mine = items\n    mine.append(1)\n    return len(mine)\n";
    assert_eq!(copies(source).unwrap(), ["`mine` is copied here, since the caller still holds it"]);
}

#[test]
fn a_field_of_a_tables_item_is_followed_and_a_sibling_isnt_shared() {
    let held = "from std.collections import Id, Table\n\nstruct Unit:\n    team: str\n    items: list[int]\n\n\
                struct World:\n    units: Table[Unit]\n\n\
                def f(ref world: World, actor: Id[Unit]) -> int:\n    medic = world.units[actor]\n    \
                HOLD = medic.HOLD\n    world.units[actor].items.append(1)\n    return len(f\"{HOLD}\")\n";
    assert_eq!(copies(&held.replace("HOLD", "team")).unwrap(), Vec::<String>::new());
    assert_eq!(
        copies(&held.replace("HOLD", "items")).unwrap(),
        ["`world.units[actor].items` is copied here, since `items` still holds it and is used again"]
    );
}

#[test]
fn a_field_changed_in_place_is_named_and_a_sibling_isnt_shared() {
    let source = "struct World:\n    positions: list[int]\n    names: list[str]\n\n\
                  def f(ref world: World) -> int:\n    snapshot = world.positions\n    world.names.append(\"a\")\n    \
                  world.positions.append(1)\n    return len(snapshot)\n";
    assert_eq!(
        copies(source).unwrap(),
        ["`world.positions` is copied here, since `snapshot` still holds it and is used again"]
    );
}

#[test]
fn appending_to_a_field_alone_copies_nothing() {
    let source = "struct World:\n    positions: list[int]\n\n\
                  def f(ref world: World):\n    world.positions.append(1)\n    world.positions[0] = 2\n";
    assert_eq!(copies(source).unwrap(), Vec::<String>::new());
}

#[test]
fn a_loop_that_shares_and_changes_each_time_round_is_hot() {
    let source = "def f(n: int) -> int:\n    mut xs = [n]\n    mut total = 0\n    for at in range(n):\n        \
                  snapshot = xs\n        xs[0] = at\n        total += len(snapshot)\n    return total\n";
    let found = found(source).unwrap();
    let copy = found.iter().find(|finding| matches!(finding.cost, Cost::Copy { .. })).unwrap();
    assert_eq!(copy.loops, 1);
    assert!(copy.is_hot());
    assert!(copy.per_iteration(), "it's shared again each time round");
}

#[test]
fn a_copy_of_what_was_shared_before_a_loop_happens_once() {
    let source = "def f(n: int) -> int:\n    mut xs = [n]\n    snapshot = xs\n    for at in range(n):\n        \
                  xs[0] = at\n    return len(snapshot) + len(xs)\n";
    let found = found(source).unwrap();
    let copy = found.iter().find(|finding| matches!(finding.cost, Cost::Copy { .. })).unwrap();
    assert_eq!(copy.loops, 1);
    assert!(!copy.per_iteration(), "after the first time round, `xs` has its own buffer");
}

#[test]
fn a_copy_in_a_function_a_loop_calls_happens_each_time() {
    let source = "def bump(n: int) -> int:\n    mut xs = [n]\n    snapshot = xs\n    xs.append(1)\n    return len(snapshot) + len(xs)\n\n\
                  def f(n: int) -> int:\n    mut total = 0\n    for at in range(n):\n        total += bump(at)\n    return total\n";
    let found = found(source).unwrap();
    let copy = found.iter().find(|finding| matches!(finding.cost, Cost::Copy { .. })).unwrap();
    assert!(copy.per_iteration());
}

#[test]
fn what_the_caller_may_hold_isnt_counted_each_time() {
    // Whether `items` is still held depends on each caller, so it's only a maybe.
    let source = "def bump(items: list[int]) -> int:\n    mut mine = items\n    mine.append(1)\n    return len(mine)\n\n\
                  def f(n: int) -> int:\n    mut total = 0\n    for at in range(n):\n        total += bump([at])\n    return total\n";
    let found = found(source).unwrap();
    let copy = found.iter().find(|finding| matches!(finding.cost, Cost::Copy { .. })).unwrap();
    assert!(copy.is_hot());
    assert!(!copy.per_iteration());
}

#[test]
fn changing_a_container_doesnt_copy_what_it_holds() {
    let source = "struct Reader:\n    text: str\n    at = 0\n\n    def step(ref self):\n        self.at += 1\n\n\
                  def f(text: str) -> int:\n    mut reader = Reader(text=text)\n    reader.step()\n    return reader.at + len(text)\n";
    assert_eq!(copies(source).unwrap(), Vec::<String>::new());
}

#[test]
fn a_value_put_into_a_container_is_copied_when_changed() {
    let source = "def f(n: int) -> int:\n    mut xs = [n]\n    mut rows: list[list[int]] = []\n    rows.append(xs)\n    \
                  xs.append(1)\n    return len(rows) + len(xs)\n";
    assert_eq!(
        copies(source).unwrap(),
        ["`xs` is copied here, since it was put into `rows`, which is used again"]
    );
    let found = found(source).unwrap();
    let copy = found.iter().find(|finding| matches!(finding.cost, Cost::Copy { .. })).unwrap();
    assert!(matches!(&copy.cost, Cost::Copy { why: Shared::PutInto { later: Some(_), .. }, .. }));
}

/// A copy points at where what still holds the value is read next, past the change that copies
/// it: on a later line of the same block, even when the change reads the holder too, as
/// `xs.extend(snapshot)` does, and in a block after it, as one of an `if`'s.
#[test]
fn a_copy_points_at_where_its_holder_is_read_next() {
    let later_line = |source: &str| -> Option<usize> {
        let found = found(source).unwrap();
        let copy = found.iter().find(|finding| matches!(finding.cost, Cost::Copy { .. }))?;
        let Cost::Copy { why: Shared::HeldBy { later, .. } | Shared::PutInto { later, .. }, .. } = &copy.cost
        else {
            return None;
        };
        let at = usize::try_from(later.as_ref()?.start).ok()?;
        Some(source.get(..at)?.matches('\n').count() + 1)
    };
    let same_block = "def f(n: int) -> int:\n    mut xs = [n]\n    snapshot = xs\n    xs.extend(snapshot)\n    \
                      return len(snapshot) + len(xs)\n";
    assert_eq!(later_line(same_block), Some(5));
    let later_block = "def f(n: int) -> int:\n    mut xs = [n]\n    snapshot = xs\n    xs.append(1)\n    \
                       if n > 0:\n        return len(snapshot)\n    return len(xs)\n";
    assert_eq!(later_line(later_block), Some(6));
}

#[test]
fn a_moved_value_is_never_copied() {
    // `xs` isn't used after `ys` takes it, so `ys` changes the only buffer.
    let source =
        "def f(n: int) -> int:\n    xs = [n]\n    mut ys = xs\n    ys.append(1)\n    return len(ys)\n";
    assert_eq!(copies(source).unwrap(), Vec::<String>::new());
}

#[test]
fn a_mut_name_read_from_a_place_is_a_copy_when_the_place_is_read_after() {
    let source = "struct Box:\n    items: list[int]\n\n\
                  def f(ref box: Box) -> int:\n    mut items = box.items\n    items.append(1)\n    return len(box.items) + len(items)\n";
    let found = copies(source).unwrap();
    assert_eq!(found.len(), 1, "{found:?}");
    assert!(found[0].contains("`items` is copied"), "{found:?}");
}

#[test]
fn allocations_say_what_and_how_many_loops_theyre_in() {
    let source = "def f(n: int) -> int:\n    mut total = 0\n    for at in range(n):\n        \
                  for other in range(n):\n            xs = [at, other]\n            total += len(xs)\n    return total\n";
    assert!(
        allocations(source).unwrap().contains(&("this list may allocate".to_owned(), 2)),
        "{:?}",
        allocations(source).unwrap()
    );
}

#[test]
fn a_part_of_a_split_is_named_as_the_program_wrote_it() {
    let source = "def f(texts: list[str]) -> int:\n    mut total = 0\n    for text in texts:\n        \
                  for part in text.split(\",\"):\n            total += len(part)\n        \
                  total += len(text.split(\"/\")[1])\n    return total\n";
    let found = allocations(source).unwrap();
    let parts = found.iter().filter(|(said, _)| said == "this part of a split may allocate");
    assert_eq!(parts.map(|(_, loops)| *loops).collect::<Vec<_>>(), [2, 1], "{found:?}");
    assert!(found.iter().all(|(said, _)| !said.contains("intrinsics")), "{found:?}");
}

#[test]
fn hot_code_comes_first() {
    let source = "def f(n: int) -> list[int]:\n    mut out = [n]\n    for at in range(n):\n        \
                  out.append(at)\n    return out\n";
    let found = allocations(source).unwrap();
    assert_eq!(found.first().map(|(_, loops)| *loops), Some(1), "{found:?}");
}

#[test]
fn numbers_and_plain_structs_cost_nothing() {
    let source = "struct Point:\n    x: float\n    y: float\n\n\
                  def f(p: Point, n: int) -> float:\n    mut total = 0.0\n    mut at = 0\n    while at < n:\n        \
                  q = Point(x=p.x + 1.0, y=p.y)\n        total += q.x\n        at += 1\n    return total\n";
    assert_eq!(found(source).unwrap(), []);
}

#[test]
fn a_function_called_from_a_loop_is_hot_however_far_away() {
    let source = "def leaf(n: int) -> int:\n    xs = [n]\n    return len(xs)\n\ndef middle(n: int) -> int:\n    return leaf(n)\n\n\
                  def f(n: int) -> int:\n    mut total = 0\n    for at in range(n):\n        total += middle(at)\n    return total\n";
    let found = found(source).unwrap();
    let leaf = found.iter().find(|finding| finding.function == "leaf").unwrap();
    assert_eq!(leaf.loops, 0);
    assert_eq!(leaf.called_from_loop.as_deref(), Some("f"));
}

#[test]
fn every_example_can_be_reported_on() {
    let dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../examples");
    for entry in std::fs::read_dir(dir).unwrap() {
        let path = entry.unwrap().path();
        if path.extension().is_some_and(|extension| extension == "fen") {
            let Ok(mut module) = fennec_syntax::parse(&std::fs::read_to_string(&path).unwrap()) else {
                continue;
            };
            let Ok(checked) = fennec_check::check_and_resolve(&mut module) else { continue };
            for finding in costs(&lower(&module, &checked)) {
                assert!(!finding.span.in_prelude(), "{}: {finding:?}", path.display());
            }
        }
    }
}

#[test]
fn a_shared_value_is_never_copied_and_making_one_allocates() {
    let source = "struct Account:\n    log = list[int]()\n\n    def add(ref self, amount: int):\n        \
                  self.log.append(amount)\n\ndef main(stdout: Stdout):\n    shared account = Account()\n    \
                  same = account\n    lock same as ref held:\n        held.add(1)\n    lock account as held:\n        \
                  stdout.print(held)\n";
    assert_eq!(copies(source).unwrap(), Vec::<String>::new());
    let made = allocations(source).unwrap();
    assert!(made.contains(&("this `shared Account` may allocate".to_owned(), 0)), "{made:?}");
}

#[test]
fn a_name_for_one_field_holds_only_that_field() {
    let source = "struct Unit:\n    team: str\n    items: list[int]\n\nstruct World:\n    units: list[Unit]\n\n\
                  def f(ref world: World) -> int:\n    unit = world.units[0]\n    team = unit.team\n    \
                  _ = world.units[0].items.pop(0)\n    return len(team)\n";
    assert_eq!(copies(source).unwrap(), Vec::<String>::new());
}

/// The copies a program's source gives, worked out on a thread of its own: a walk that never
/// settles fails the test, rather than hanging it.
fn settled_copies(source: &str) -> Result<Vec<String>, String> {
    let (sender, receiver) = std::sync::mpsc::channel();
    let source = source.to_owned();
    std::thread::spawn(move || sender.send(copies(&source)));
    let settled = receiver.recv_timeout(std::time::Duration::from_secs(30));
    settled.map_err(|_| "the walk didn't settle in 30 seconds".to_owned())?
}

/// A `Table` read, written back and walked by `for ref` in a loop, as `ranged/c06_table.fen`
/// does: what's put into the table and taken out again each time round is the same unit, not an
/// item of it, so the walk settles.
const TABLE_ROUND: &str = "from std.collections import Id, Table\n\nstruct Unit:\n    health: int\n\n\
def scan(ref units: Table[Unit], starts: list[int], order: list[int]) -> int:\n    mut ids = list[Id[Unit]]()\n    \
mut total = 0\n    for at in range(starts[0], starts[1]):\n        value = order[at]\n        \
ids.append(units.add(Unit(health=value)))\n        for ref unit in units:\n            unit.health += 1\n        \
mut first = units[ids[0]]\n        first.health += value\n        units[ids[0]] = first\n        if value == 7:\n            \
_ = units.remove(ids[1])\n        total += len(units)\n    for unit in units:\n        total += unit.health\n    \
return total\n";

/// A tree walked down through two fields in turn, in loops in loops: each name holds a part of
/// `start` further down each time round, which the walk counts as somewhere in `start` once the
/// path comes back to a type it went through.
const TREE_ROUND: &str = "struct Tree:\n    value: int\n    left: list[Tree]\n    right: list[Tree]\n\n\
def walk(start: Tree, rounds: int) -> int:\n    mut node = start\n    mut total = 0\n    for _ in range(rounds):\n        \
for _ in range(rounds):\n            for _ in range(rounds):\n                ahead = node.left[0]\n                \
back = ahead.right[0]\n                node = back\n                total += node.value\n            \
mut other = node.right\n            other.append(start)\n            node = other[0]\n    return total + start.value\n";

#[test]
fn a_walk_round_a_loop_settles_however_far_its_paths_go() {
    assert_eq!(settled_copies(TABLE_ROUND).unwrap(), Vec::<String>::new());
    assert_eq!(
        settled_copies(TREE_ROUND).unwrap(),
        ["`other` is copied here, since the caller still holds it"]
    );
}

/// The time grew with the cube of a function's length: 400 `if`s in a row took 23 seconds with
/// optimizations, and 225 `with launch` blocks a minute.
#[test]
fn a_long_function_is_walked_in_time_that_grows_with_it() {
    let checks: String = (0..800)
        .map(|at| format!("    if total == {at}: total += {}\n", at % 5 + 1))
        .collect::<Vec<_>>()
        .concat();
    let branches = format!("def f() -> int:\n    mut total = 0\n{checks}    return total\n");
    assert_eq!(settled_copies(&branches).unwrap(), Vec::<String>::new());
    let blocks: String = (0..200)
        .map(|at| format!("    with launch(() => shown({at}))?:\n        assert len(items) == 1\n"))
        .collect::<Vec<_>>()
        .concat();
    let launches = format!(
        "def shown(at: int):\n    assert at >= 0\n\ndef main():\n    items = [1]\n{blocks}    assert items[0] == 1\n"
    );
    assert_eq!(settled_copies(&launches).unwrap(), Vec::<String>::new());
}

/// An operator's name can hold the bracket that a copy's types start with.
#[test]
fn a_copy_is_shown_by_the_name_the_program_writes() {
    let shown = ["total", "total[int]", "Grid.[]", "Grid.[][int]", "Grid.[][list[int]]", "Mat4.*@float"];
    let written = ["total", "total", "Grid.[]", "Grid.[]", "Grid.[]", "Mat4.*"];
    assert_eq!(shown.map(shown_name), written);
    assert!(is_copy_of("Grid.[][int]", "Grid.[]") && is_copy_of("total", "total"));
    assert!(!is_copy_of("totals[int]", "total") && !is_copy_of("Grid.[]", "Grid.[][int]"));
}

/// What a generator in brackets goes over has a name only the compiler gives, so a copy it keeps
/// is said in words.
#[test]
fn a_copy_a_generator_holds_is_said_in_words() {
    let source = "def times(items: Iterator[int], by: int) -> Iterator[int]:\n    for item in items:\n        \
                  yield item * by\n\n\
                  def main(stdout: Stdout):\n    mut more = [1, 2, 3]\n    \
                  for n in times((n for n in more), more.pop() else 9):\n        stdout.print(n)\n";
    let said = copies(source).unwrap();
    assert_eq!(said, ["`more` is copied here, since a generator still holds it and is used again"]);
}

/// A `with`'s source written in where it's called, and what a `lock` holds, are named apart from the
/// program's own names. What's said of them has the names the program wrote.
#[test]
fn a_name_the_compiler_made_is_shown_as_the_program_wrote_it() {
    let source = "def opened(names: list[str]) -> with list[str]:\n    mut mine = names\n    \
                  mine.append(\"more\")\n    lend mine\n\n\
                  def main(stdout: Stdout):\n    names = [\"a\"]\n    with opened(names) as mine:\n        \
                  stdout.print(len(mine))\n    with opened([\"b\"]) as mine:\n        \
                  stdout.print(len(mine), names)\n";
    let copied = copies(source).unwrap();
    assert!(copied.iter().any(|message| message.starts_with("`mine` is copied here")), "{copied:?}");
    assert!(copied.iter().all(|message| !message.contains("__")), "{copied:?}");
}

/// A list of a type with its own order is sorted by library functions a program can't name. Together
/// they're what the call reaches, said once.
#[test]
fn library_functions_a_program_cant_name_arent_named() {
    let source = "struct Money:\n    cents: int\n\n    def <(self, other: Money) -> bool:\n        \
                  return self.cents < other.cents\n\n\
                  def least(items: list[Money]) -> int:\n    return sorted(items)[0].cents\n";
    let said = allocations(source).unwrap();
    assert_eq!(said, [("what this calls may allocate".to_owned(), 0)]);
}
