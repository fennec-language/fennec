//! The order things run in: assignments, operands and arguments, left to right.

use super::common::{
    prints_holding_nothing, prints_in_both_builds, ready, same_as_expected, same_as_expected_in_both_builds,
};

/// A value stored into another keeps what it held when a name it came from changes after: in a
/// tuple, a dict, a list by `insert`, a closure, a struct, an optional and a comprehension.
#[test]
fn a_stored_value_keeps_what_it_held() -> std::io::Result<()> {
    if !ready() {
        return Ok(());
    }
    prints_in_both_builds(
        "stored_values_keep_theirs",
        include_str!("../fixtures/stored_values_keep_theirs.fen"),
        "([1, 2], 1) [9, 2]\n{\"k\": [1, 2]} [9, 2]\n[[1, 2], [0]] [9, 2]\n3 [9, 2]\n{\"k\": [1, 2]} [9, 2]\n\
         Box(item=[1, 2]) [9, 2]\n[1, 2] [9, 2]\n{\"k\": [1, 2]} [1, 2] [9, 2]\n\
         (\"text that is long enough to live in a block\", 2) 44\n[[1, 2], [1, 2]] [9, 2]\n",
    )
}

/// The middle of a chain of comparisons is worked out once, as `f()` in `0 < f() < 5`, whatever it
/// gives and wherever the chain stands: in a guard, a `while`, a comprehension, an arrow function,
/// inside another chain, or with a `?` in it. Nothing it made is left.
#[test]
fn the_middle_of_a_chain_of_comparisons_is_worked_out_once() -> std::io::Result<()> {
    if !ready() {
        return Ok(());
    }
    prints_holding_nothing(
        "middles_of_chains",
        include_str!("../fixtures/middles_of_chains.fen"),
        include_str!("../fixtures/middles_of_chains.out"),
    )
}

/// A generator that stops before a row of comparisons, or of `and` and `or`, keeps nothing of it: a
/// middle the row hadn't got to was kept as a list that wasn't there, and crashed the program.
#[test]
fn a_generator_stops_before_a_chain_of_comparisons() -> std::io::Result<()> {
    if !ready() {
        return Ok(());
    }
    prints_holding_nothing(
        "chained_in_a_generator",
        include_str!("../fixtures/chained_in_a_generator.fen"),
        include_str!("../fixtures/chained_in_a_generator.out"),
    )
}

/// A generator with `ref` names of different types is one a loop can run in place: what's left where
/// each name was took one name in the loop, so `main` had an `int` where a struct went and didn't build.
#[test]
fn a_loop_runs_a_generator_with_ref_names_of_its_own() -> std::io::Result<()> {
    if !ready() {
        return Ok(());
    }
    prints_holding_nothing(
        "refs_in_a_generator",
        include_str!("../fixtures/refs_in_a_generator.fen"),
        include_str!("../fixtures/refs_in_a_generator.out"),
    )
}

/// A call given a generator works out its arguments left to right, the generator's own too, and the
/// generator reads the names around it as they were when it was made: what's after it in the call can
/// change one, as `bump(ref k)` does. The generator's were worked out last when a loop ran its body in
/// place, so it read `k` as changed.
#[test]
fn a_call_given_a_generator_works_out_its_arguments_left_to_right() -> std::io::Result<()> {
    if !ready() {
        return Ok(());
    }
    prints_holding_nothing(
        "arguments_beside_a_generator",
        include_str!("../../../../examples/arguments_beside_a_generator.fen"),
        include_str!("../../../../examples/arguments_beside_a_generator.out"),
    )
}

/// A loop's body can change a name its generator reads in every way there is: a `for ref`, a case's
/// `ref`, a method, a field, a `ref` argument, at any depth. The generator reads what the name was.
#[test]
fn a_loop_changes_what_its_generator_reads_without_it_seeing() -> std::io::Result<()> {
    if !ready() {
        return Ok(());
    }
    prints_holding_nothing(
        "loops_changing_what_they_read",
        include_str!("../fixtures/loops_changing_what_they_read.fen"),
        include_str!("../fixtures/loops_changing_what_they_read.out"),
    )
}

/// `rows[next()] += a + b` finds its place once, reads it once and writes it once. It was once built
/// as `+= a` then `+= b`, so `next()` ran twice and two rows were written, a type's own `[]=` ran for
/// each piece, and a field's `where` rule was checked on a half-added value.
#[test]
fn adding_to_a_place_finds_it_once() -> std::io::Result<()> {
    if !ready() {
        return Ok(());
    }
    prints_holding_nothing(
        "adding_to_a_place",
        include_str!("../fixtures/adding_to_a_place.fen"),
        include_str!("../fixtures/adding_to_a_place.out"),
    )
}

/// `for ref v in rows[next()]: v += 1` works `next()` out once. It was once worked out again to read
/// the list, so the loop read one row and wrote into another, and a `Table`'s was each round.
#[test]
fn a_for_ref_loop_finds_its_place_once() -> std::io::Result<()> {
    if !ready() {
        return Ok(());
    }
    prints_holding_nothing(
        "for_ref_finds_its_place_once",
        include_str!("../fixtures/for_ref_finds_its_place_once.fen"),
        include_str!("../fixtures/for_ref_finds_its_place_once.out"),
    )
}

/// An assignment goes left to right: the place written is the one named before the value runs,
/// and `+=` adds to what was there before it, whatever the value changes by `ref`.
#[test]
fn an_assignment_goes_left_to_right() -> std::io::Result<()> {
    if !ready() {
        return Ok(());
    }
    prints_in_both_builds(
        "assignment_order",
        "struct Total:
    v: int

def inc(ref i: int) -> int:
    i += 1
    return i * 10

def text(ref k: str) -> int:
    k = \"b\"
    return 5

def bump(ref t: Total) -> int:
    t.v = 10
    return 2

def main(stdout: Stdout):
    mut xs = [0, 0, 0]
    mut i = 0
    xs[i] = inc(ref i)
    stdout.print(xs, i)

    mut m = {\"a\": 1, \"b\": 2}
    mut k = \"a\"
    m[k] = text(ref k)
    stdout.print(m, k)

    mut a = [[0, 0], [0, 0]]
    mut r = 0
    a[r][r] = inc(ref r)
    stdout.print(a, r)

    mut t = Total(v=0)
    t.v += bump(ref t)
    stdout.print(t)

    mut u = Total(v=0)
    u.v = u.v + bump(ref u)
    stdout.print(u)

    mut ys = [1, 2]
    mut j = 0
    ys[j] += inc(ref j)
    stdout.print(ys, j)

    mut n = 1
    n += inc(ref n)
    stdout.print(n)
",
        "[10, 0, 0] 1\n{\"a\": 5, \"b\": 2} b\n[[10, 0], [0, 0]] 1\nTotal(v=2)\nTotal(v=2)\n[11, 2] 1\n21\n",
    )
}

/// What's read as an argument keeps the value it had, in order, while a later `mut` argument
/// changes it and what's known of it ends: both the order arguments run in and an index that
/// changes have to hold at once.
const READ_THEN_CHANGED: &str = r#"def bump(ref at: int) -> int:
    at += 1
    return at

def pair(a: int, b: int) -> str:
    return f"{a}/{b}"

def three(a: int, b: int, c: int) -> str:
    return f"{a}/{b}/{c}"

def listed(a: list[int], b: int) -> str:
    return f"{a}/{b}"

def put(a: int, ref item: int, ref at: int) -> str:
    at += 1
    item += 100
    return f"{a}"

def maybe_cleared(a: int, ref value: int?) -> int:
    value = None
    return a

def main(stdout: Stdout):
    # An index read as an argument, then changed by a later one.
    mut i = 0
    stdout.print(pair(i, b=bump(ref i)), i)
    mut xs = [10, 20, 30, 40]
    stdout.print(pair(xs[i], b=bump(ref i)), i, xs[i])
    stdout.print(three(i, b=xs[i], c=bump(ref i)), i)
    i = 0
    stdout.print(i, xs[i], bump(ref i), xs[i], i)

    # What it remembered about the index ends, in order, with the old read kept.
    mut j = 0
    xs[j] = 11
    held = pair(xs[j], b=bump(ref j))
    xs[j] = 22
    stdout.print(held, j, xs)

    # A place and an index the call changes, held apart, since one can't pick the other.
    mut k = 0
    mut ys = [1, 2, 3]
    first = k
    stdout.print(put(first, ref ys[first], ref k), k, ys)
    second = k
    stdout.print(put(second, ref ys[second], ref k), k, ys)

    # A list read as an argument, then changed by a later one, and its length.
    mut zs = [1, 2, 3]
    stdout.print(listed(zs, zs.pop() else 0), zs)
    stdout.print(zs, zs.pop(), len(zs))

    # An optional given to what can clear it, its value held in a name first.
    mut maybe: int? = 3
    if maybe is not None:
        read = maybe
        stdout.print(maybe_cleared(read, ref maybe), maybe is None)
"#;

#[test]
fn what_an_argument_read_keeps_its_value_when_a_later_one_changes_it() -> std::io::Result<()> {
    if !ready() {
        return Ok(());
    }
    same_as_expected_in_both_builds("read_then_changed", READ_THEN_CHANGED)
}

/// Every binary operator has an assigning form, which applies it and writes the result back, as in
/// Python: `//=`, `%=` and `**=` among them (#2308). Each gives what its operator gives, on an
/// `int`, a `float` and a `u8`.
#[test]
fn every_assigning_form_gives_what_its_operator_gives() -> std::io::Result<()> {
    if !ready() {
        return Ok(());
    }
    prints_in_both_builds(
        "assigning_forms",
        "def main(stdout: Stdout):
    mut n = 100
    n += 7
    n -= 2
    n *= 3
    n //= 4
    n %= 50
    n **= 2
    mut bits = 12
    bits &= 10
    bits |= 1
    bits ^= 15
    bits <<= 3
    bits >>= 1
    mut x = 7.5
    x /= 2.0
    mut small: u8 = 200
    small //= 3
    small %= 7
    stdout.print(n, bits, x, small)
",
        "784 24 3.75 3\n",
    )
}

/// Every way out of a `with` block runs its source's cleanup, innermost first when several are left
/// at once: the code after `lend` for a success-style way out (`return`, `break`, `continue`, an
/// `else` doing one of those, a `return` in a nested `if` or a `match`), and `lend x except:` for a
/// failure-style one (`fail`, `?` on a line, kept, or in an expression, an `else` that fails, a
/// A `?` failing inside an expression inside a `with` block runs the source's cleanup wherever it
/// sits: inside another `?`'s call, in a `return`, an assignment or a line of its own, a field read
/// off it, an index, an f-string, a list item, a slice's bounds, a match's subject, a conditional's
/// test, and `f()? else fail ...` on a `T? fails E` call. With nothing failing, each gives what it
/// Arguments and operands run left to right whatever `?`s are among them: what's written to a
/// `?`'s left runs before it and what's to its right after it, with the `?` failing and passing,
/// nested and outermost, in a call, an operator, an f-string and a list, inside a `with` block and
/// outside one. A failure in the block runs its cleanup after what ran to its left, and nothing to
/// its right runs. A name read to a `?`'s left is read before the `?`'s call changes it through
/// `ref`.
#[test]
fn arguments_run_left_to_right_around_a_question_mark() -> std::io::Result<()> {
    if !ready() {
        return Ok(());
    }
    prints_in_both_builds(
        "question_order",
        include_str!("../fixtures/question_order.fen"),
        include_str!("../fixtures/question_order.out"),
    )
}

/// What a `sum` goes over is worked out before its `start`: a `range`, a list, a dict's view, a
/// `zip`, a generator that can fail, a type with its own `iter` and `parallel`. A `start` that
/// changes the list gone over leaves the sum as it was, and one that's a name is read after what's
/// gone over changed it.
#[test]
fn a_sums_start_is_worked_out_after_what_it_goes_over() -> std::io::Result<()> {
    if !ready() {
        return Ok(());
    }
    prints_in_both_builds(
        "sum_start_after_items",
        include_str!("../fixtures/sum_start_after_items.fen"),
        include_str!("../fixtures/sum_start_after_items.out"),
    )
}

/// Evaluation runs left to right: an operand keeps the value it had when it was read, even if one
/// after it changes what it names.
#[test]
fn an_earlier_operand_keeps_its_value_when_a_later_one_changes_it() -> std::io::Result<()> {
    if !ready() {
        return Ok(());
    }
    same_as_expected(
        "left_to_right",
        r#"struct Box:
    items: list[int]
    count: int

    def grow(ref self) -> int:
        self.items.append(9)
        self.count = self.count + 1
        return self.count

struct Pair:
    first: list[int]
    second: int

def show(a: list[int], b: int) -> str:
    return f"{a} {b}"

def take(ref a: list[int]) -> int:
    return a.pop() else 0

def pair(a: int, b: int) -> str:
    return f"{a} {b}"

def bump(ref a: int) -> int:
    a = a + 1
    return a

def through(called: (list[int], int) -> str, ref items: list[int]) -> str:
    return called(items, items.pop() else 0)

def main(stdout: Stdout):
    mut xs = [1, 2, 3]
    stdout.print(xs, xs.pop())
    stdout.print(xs)
    mut ys = [1, 2, 3]
    stdout.print(show(ys, ys.pop() else 0), ys)
    mut zs = [1, 2, 3]
    stdout.print(show(zs, take(ref zs)), zs)
    mut d = {1: 2, 3: 4}
    stdout.print(d, d.pop(1), d)
    mut e = {1: 2, 3: 4}
    stdout.print(len(e), e.pop(1), len(e))
    mut n = 1
    stdout.print(pair(n, b=bump(ref n)), n)
    stdout.print(n, bump(ref n), n)
    mut b = Box(items=[1], count=0)
    stdout.print(b.count, b.grow(), b.count)
    stdout.print(b.items, b.grow(), b.items)
    stdout.print(b, b.grow(), b)
    mut q = [1]
    stdout.print([q, [q.pop() else 0]], q)
    mut r = [1, 2]
    stdout.print((r, r.pop()), r)
    mut s = [1, 2]
    stdout.print(f"{s} {s.pop()} {s}")
    mut u = [1, 2]
    stdout.print(show(u, len(show(u, u.pop() else 0))), u)
    mut v = [1, 2]
    stdout.print(v[0], v.pop(0), v[0])
    mut w = [1, 2, 3]
    stdout.print(w[(w.pop() else 0) - 3], w)
    mut x = [1, 2, 3]
    stdout.print(x[:x.pop() else 0], x)
    mut f = 2
    stdout.print(f + bump(ref f), f)
    mut i = [1]
    stdout.print(Pair(first=i, second=i.pop() else 0), i)
    mut j = [1]
    stdout.print(Pair(second=j.pop() else 0, first=j), j)
    mut m = [1, 2]
    stdout.print([m.pop(), len(m), m.pop(), len(m)], m)
    mut o = [1, 2]
    stdout.print(through((a, b) => show(a, b), ref o), o)
    mut t = {1: 1, 2: 2}
    stdout.print(t.get((t.pop(2) else 0) - 1), t.get(t.pop(1) else 0), t)
    mut aa = "a"
    mut ab = [aa]
    stdout.print(ab, ab.pop(), aa)
"#,
    )
}

/// What a method is called on is read before its arguments, and a closure before its own: an
/// argument that changes it, like `tally.show(tally.grow())`, leaves the call made on it as it was.
#[test]
fn a_call_reads_what_it_is_made_on_before_its_arguments() -> std::io::Result<()> {
    if !ready() {
        return Ok(());
    }
    same_as_expected_in_both_builds(
        "receiver_first",
        r#"struct Box:
    items: list[int]
    count: int

    def show(self, given: int) -> str:
        return f"{self.items} {self.count} {given}"

    def grow(ref self) -> int:
        self.items.append(9)
        self.count += 1
        return self.count

    def again(ref self) -> str:
        return self.show(self.grow())

struct Pair:
    left: Box
    right: int

    def shown(self, given: int) -> str:
        return f"{self.left.count} {self.right} {given}"

def swap(ref called: (int) -> int) -> int:
    first = called(0)
    called = (x) => x * 10
    return first

def main(stdout: Stdout):
    mut tally = Box(items=[1], count=0)
    stdout.print(tally.show(tally.grow()))
    stdout.print(tally.show(given=tally.grow()))
    stdout.print(tally.again(), tally.count)
    stdout.print(tally.show(0) + " " + tally.show(tally.grow()))
    stdout.print(tally.show(tally.grow()).upper(), tally.count)
    mut pair = Pair(left=Box(items=[], count=0), right=7)
    stdout.print(pair.shown(pair.left.grow()))
    stdout.print(pair.left.show(pair.left.grow()))
    mut boxes = [Box(items=[], count=0)]
    stdout.print(boxes[0].show(boxes[0].grow()))
    mut called: (int) -> int = (x) => x + 1
    stdout.print(called(swap(ref called)), called(1))
    return
"#,
    )
}
