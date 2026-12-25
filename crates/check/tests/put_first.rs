//! `groups.setdefault(key, []).append(item)`, which changes the dict's own value: where it can be
//! written, and what a change through it is held to, as one through `groups[key]` is.

use crate::{helps, problems};

const NONE: [&str; 0] = [];

fn with_shown(program: &str) -> String {
    format!("def shown[T](value: T): pass\n\n{}", crate::dedent(program))
}

const INSIDE: &str = "a value `setdefault` puts in can be changed only by a line that starts with it";

#[test]
fn a_line_that_starts_with_it_changes_the_dict() {
    let program = "
        struct Bag:
            items = list[str]()
            count = 0

            def add(ref self, item: str) -> int:
                self.items.append(item)
                return len(self.items)

        struct Shop:
            bags = dict[str, Bag]()

            def give(ref self, who: str, item: str) -> int:
                return self.bags.setdefault(who, Bag()).add(item)

        def grouped[K, V](pairs: list[(K, V)]) -> dict[K, list[V]]:
            mut out: dict[K, list[V]] = {}
            for key, value in pairs: out.setdefault(key, []).append(value)
            return out

        def f(ref rows: dict[str, dict[int, int]], ref all: list[dict[int, set[int]]], ref shop: Shop) -> int:
            rows.setdefault('a', {})[1] = 2
            rows.setdefault('a', {})[1] += 2
            all[0].setdefault(3, set()).add(4)
            shop.bags.setdefault('a', Bag()).count += 1
            shop.bags.setdefault('a', default=Bag()).items.append('b')
            last = shop.bags.setdefault('a', Bag()).items.pop() else 'none'
            shown((last, grouped([(1, 'a')])))
            return shop.bags.setdefault('a', Bag()).add('c')
    ";
    assert_eq!(problems(&with_shown(program)), NONE);
}

#[test]
fn anywhere_else_a_change_is_refused() {
    let program = "
        def grow(ref row: list[int]): row.append(1)

        def f(ref out: dict[str, list[int]]) -> int:
            shown((len(out), out.setdefault('a', []).pop()))
            grow(ref out.setdefault('a', []))
            if out.setdefault('a', []).pop() is None: return 1
            count = 1 + (out.setdefault('a', []).pop() else 0)
            out.setdefault('a', []).append(out.setdefault('b', []).pop() else 0)
            return count
    ";
    let at = |place: &str| format!("{INSIDE} @ out.setdefault(\"{place}\", [])");
    assert_eq!(problems(&with_shown(program)), [at("a"), at("a"), at("a"), at("a"), at("b")]);
    assert!(
        helps(&with_shown(program))
            .iter()
            .all(|help| help.contains("`if key not in groups: groups[key] = []`"))
    );
    // A copy, as every call gives.
    let copied = "
        def f(ref out: dict[str, list[int]]) -> list[int]:
            mut kept = out.setdefault('a', [])
            kept.append(1)
            for item in out.setdefault('b', []): shown(item)
            return kept
    ";
    assert_eq!(problems(&with_shown(copied)), NONE);
}

/// A method of that name on a type of the program's own gives a copy, as a dict's other methods do.
#[test]
fn another_types_method_of_that_name_gives_a_copy() {
    let program = "
        struct Store:
            held: dict[str, list[int]]

            def setdefault(ref self, key: str, first: list[int]) -> list[int]:
                if key not in self.held: self.held[key] = first
                return self.held[key]

        def f(ref store: Store): store.setdefault('a', []).append(1)

        def g(ref out: dict[str, list[int]]): out.values()[0].append(1)
    ";
    let copy = "`append` changes it, so call it on something held in a mut name, like `items.append(...)`";
    assert_eq!(
        problems(&with_shown(program)),
        [format!("{copy} @ store.setdefault(\"a\", [])"), format!("{copy} @ out.values()[0]")]
    );
}

/// The dict is what's changed, so it's what has to be held in a mut name, and it's said once.
#[test]
fn the_dict_has_to_be_one_that_can_change() {
    let program = "
        def made() -> dict[str, list[int]]: return {}

        def f(rows: dict[str, list[int]]):
            rows.setdefault('a', []).append(1)
            out = {'a': [1]}
            out.setdefault('a', [])[0] = 1
            shown(out)
            made().setdefault('a', []).append(1)
    ";
    assert_eq!(
        problems(&with_shown(program)),
        [
            "`rows` isn't `ref` @ rows",
            "`out` isn't mut @ out",
            "`setdefault` changes its value, so call it on something held in a mut name @ made()",
        ]
    );
}

#[test]
fn a_change_through_it_is_followed_as_one_to_the_dict_is() {
    let program = "
        struct Pile:
            items: list[int]

            def join(ref self, other: Pile): self.items.extend(other.items)

        def f(ref out: dict[str, list[int]], ref piles: dict[str, Pile]):
            for key in out: out.setdefault(key, []).append(1)
            for item in out['a']: out.setdefault('a', []).append(item)
            piles.setdefault('a', Pile([])).join(piles['a'])

        struct Room:
            pile: Pile
            piles: list[Pile]

        def g(ref rooms: dict[str, Room]):
            rooms.setdefault('a', Room(Pile([]), [])).pile.join(rooms['a'].pile)
            rooms.setdefault('a', Room(Pile([]), [])).piles[0].join(rooms['b'].piles[0])
    ";
    assert_eq!(
        problems(&with_shown(program)),
        [
            "you can't change `out` while looping over it @ out.setdefault(key, [])",
            "you can't change `out[\"a\"]` while looping over it @ out.setdefault(\"a\", [])",
            "`piles[\"a\"]` overlaps `piles[...]`, which this method changes @ piles[\"a\"]",
            "`rooms[\"a\"].pile` overlaps `rooms[...].pile`, which this method changes @ rooms[\"a\"].pile",
            "`rooms[\"b\"].piles[0]` overlaps `rooms[...].piles[0]`, which this method changes @ rooms[\"b\"].piles[0]",
        ]
    );
    // A change to a copy nothing reads after.
    let lost = "
        def lost():
            out = {'a': [1]}
            mut copied = out
            copied.setdefault('a', []).append(1)
            shown(out)

        struct Pile:
            items: list[int]

        def lost_in_a_field():
            mut copied = {'a': Pile([])}
            copied.setdefault('a', Pile([])).items.append(1)

        def lost_before_it():
            mut copied = {'a': [1]}
            copied['b'] = [2]
            copied.setdefault('a', [])[0] = 1
    ";
    assert_eq!(
        problems(&with_shown(lost)),
        [
            "this change to `copied` is lost: nothing reads `copied` after this @ copied.setdefault(\"a\", []).append(1)",
            "this change to `copied` is lost: nothing reads `copied` after this @ copied.setdefault(\"a\", Pile([])).items.append(1)",
            "this change to `copied` is lost: nothing reads `copied` after this @ copied[\"b\"] = [2]",
        ]
    );
}

/// The key and the default go by their names too, the key first, as it's worked out first.
#[test]
fn its_key_is_written_first() {
    let named = "
        def f(ref out: dict[str, list[int]]): out.setdefault(key='a', default=[]).append(1)
    ";
    assert_eq!(problems(named), NONE);
    let turned = "
        def f(ref out: dict[str, list[int]]): out.setdefault(default=[], key='a').append(1)
    ";
    assert_eq!(
        problems(turned),
        [
            "`setdefault`'s key is written first where the value it puts in is changed @ out.setdefault(default=[], key=\"a\")"
        ]
    );
    assert_eq!(helps(turned), ["write it as `groups.setdefault(key, []).append(item)`"]);
}
