//! What can be a dict key or a set item: not a type with its own `def ==`, whose hash could
//! disagree with it, wherever that type is held. A float field is fine, since floats hash as they
//! compare.

use crate::problems;

fn in_main(body: &str) -> Vec<String> {
    let text = format!(
        "from std.collections import Deque, SortedMap, SortedSet\n\n\
         struct Box[T]:\n    item: T\n\n\
         extend Box[T: Eq]:\n    def ==(self, other: Box[T]) -> bool:\n        return self.item == other.item\n\n\
         struct Holder:\n    set: SortedSet[int]\n\n\
         enum Held:\n    Some(set: SortedSet[int])\n    Nothing\n\n\
         def main(stdout: Stdout):\n    {body}\n"
    );
    problems(&text)
}

fn rejected(body: &str, name: &str) {
    let found = in_main(body);
    assert!(
        found.iter().any(|problem| problem.contains(&format!("`{name}` can't be a dict key or set item"))),
        "{body}: {found:?}"
    );
}

#[test]
fn a_generic_type_with_its_own_equality_cant_be_a_key() {
    rejected("stdout.print({Box(item=2): 1})", "Box[int]");
    rejected("stdout.print({Box(item=2)})", "Box[int]");
}

#[test]
fn std_collections_with_their_own_equality_cant_be_keys() {
    rejected("stdout.print({SortedSet.of([1]): 1})", "SortedSet[int]");
    rejected("stdout.print({SortedMap[int, int](): 1})", "SortedMap[int, int]");
    rejected("stdout.print({Deque[int](): 1})", "Deque[int]");
    rejected("stdout.print({SortedSet.of([1])})", "SortedSet[int]");
}

#[test]
fn a_struct_or_enum_holding_one_cant_be_a_key() {
    rejected("stdout.print({Holder(set=SortedSet.of([1])): 1})", "Holder");
    rejected("stdout.print({Held.Nothing: 1})", "Held");
    rejected("stdout.print({(1, SortedSet.of([1]))})", "(int, SortedSet[int])");
}

/// A struct or enum holding a float, `float` or `f32`, is a key: `-0.0` is `0.0` and NaN is NaN,
/// for `==` and hashing alike.
#[test]
fn a_struct_or_enum_holding_a_float_is_a_key() {
    let text = "struct Point:\n    x: float\n    y: f32\n\nenum Reading:\n    Level(value: float)\n    Off\n\n\
        def main(stdout: Stdout):\n    seen = {Point(x=0.0, y=f32(1.0)), Point(x=-0.0, y=f32(1.0))}\n    \
        named = {Reading.Level(value=-0.0): 1, Reading.Off: 2}\n    stdout.print(seen, named)\n";
    assert_eq!(problems(text), Vec::<String>::new());
}

/// A generic function that uses what it's given as a key is refused a type that can't be one, where
/// it's called: a struct with its own `==` counted two equal values as two, and a function or a
/// capability stopped the build.
#[test]
fn a_generic_function_keys_by_nothing_that_cant_be_a_key() {
    let program = |call: &str| {
        format!(
            "struct Name:\n    text: str\n\n    def ==(self, other: Name) -> bool:\n        \
             return self.text.lower() == other.text.lower()\n\n\
             struct Tally[T]:\n    items: list[T]\n\n    def distinct(self) -> int:\n        \
             return len(set(self.items))\n\n\
             def count[T](items: list[T]) -> int:\n    return len({{(item, 1): 0 for item in items}})\n\n\
             def outer[U](item: U) -> int:\n    return count([item])\n\n\
             def double(n: int) -> int:\n    return n * 2\n\n\
             def main(stdout: Stdout):\n    stdout.print({call})\n"
        )
    };
    let own = "`Name` has its own `==`";
    let function = "a function is a handle, used through its methods, not a value to find again";
    let capability = "a capability is how a program reaches outside itself, not a value";
    for (call, name, param, ty, why) in [
        ("count([Name(\"Ann\")])", "count", "T", "Name", own),
        ("count([[Name(\"Ann\")]])", "count", "T", "list[Name]", own),
        ("outer(Name(\"Ann\"))", "outer", "U", "Name", own),
        ("Tally([Name(\"Ann\")]).distinct()", "Tally.distinct", "T", "Name", own),
        ("outer(double)", "outer", "U", "(int) -> int", function),
        ("outer(stdout)", "outer", "U", "Stdout", capability),
    ] {
        assert_eq!(
            problems(&program(call)),
            [format!(
                "`{name}` uses what it's given as a dict key or set item: here its `{param}` is `{ty}`, which can't be one, because {why} @ {call}"
            )]
        );
    }
    for fine in ["count([1.5])", "outer((\"a\", [2]))", "Tally([\"a\"]).distinct()"] {
        assert_eq!(problems(&program(fine)), Vec::<String>::new(), "{fine}");
    }
}

/// An `Id` is a number naming a thing in a table: it can be a key, and be compared and shown, whatever
/// the thing holds or can't have done to it.
#[test]
fn an_id_holds_nothing_of_what_it_names() {
    let things = [
        "struct Thing:\n    text: str\n\n    def ==(self, other: Thing) -> bool:\n        \
         return self.text.lower() == other.text.lower()\n",
        "struct Thing:\n    word: Secret[str]\n",
        "struct Thing:\n    run: (int) -> int\n",
        "struct Thing:\n    out: Stdout\n",
        "struct Thing:\n    cell: shared list[int]\n",
    ];
    for thing in things {
        let program = format!(
            "from std.collections import Counter, Id\nfrom std.crypto import Secret\n\n{thing}\n\
             struct Uses:\n    id: Id[Thing]\n\n\
             def distinct[T: Hashable](items: list[T]) -> int:\n    return len(set(items))\n\n\
             def uses(one: Id[Thing], two: Id[Thing], stdout: Stdout) -> bool:\n    \
             kept = {{one: 1}}\n    \
             stdout.print(f\"{{one}}\", kept, distinct([one, two]), Counter.of([one, two]))\n    \
             return one == two and two in [one] and two in kept and Uses(one) == Uses(two)\n"
        );
        assert_eq!(problems(&program), Vec::<String>::new(), "{thing}");
    }
}

/// A program's own generic type that names a type and holds none of it is as an `Id` is: `Slot[Name]`
/// with one `int` field can be a key, through other types and generic functions too. One that holds
/// it anywhere can't.
#[test]
fn a_type_that_only_names_another_holds_nothing_of_it() {
    let program = |of: &str| {
        format!(
            "struct Name:\n    text: str\n\n    def ==(self, other: Name) -> bool:\n        \
             return self.text.lower() == other.text.lower()\n\n\
             struct Slot[T]:\n    at: int\n\n\
             struct Pair[T]:\n    first: Slot[T]\n    others: list[Slot[T]]\n\n\
             struct Chain[T]:\n    at: int\n    next: list[Chain[T]]\n\n\
             struct Boxed[T]:\n    slot: Slot[T]\n    items: list[T]\n\n\
             struct Around[T]:\n    boxed: Boxed[T]?\n\n\
             enum Way[T]:\n    At(slot: Slot[T])\n    Just(item: T)\n\n\
             def distinct[T](items: list[Slot[T]]) -> int:\n    return len(set(items))\n\n\
             def uses(slot: Slot[Name], keys: list[{of}]) -> int:\n    \
             return len(set(keys)) + distinct([slot])\n"
        )
    };
    for of in [
        "Slot[Name]",
        "Pair[Name]",
        "Chain[Name]",
        "Slot[Boxed[Name]]",
        "Boxed[Slot[Name]]",
        "(Slot[Name], int)",
    ] {
        assert_eq!(problems(&program(of)), Vec::<String>::new(), "{of}");
    }
    for of in ["Boxed[Name]", "Around[Name]", "Way[Name]"] {
        let said = problems(&program(of));
        let refused = format!("`{of}` can't be a dict key or set item, because `Name` has its own `==`");
        assert!(said.iter().any(|said| said.starts_with(&refused)), "{of}: {said:?}");
    }
}
