# Fennec on one page

This page is the source of truth for the language. <!-- claim: page-source-truth-for-language -->
If `decisions.md` disagrees with it, this page wins. <!-- claim: if-decisions-md-disagrees-with -->
Everything here is built unless it says **Not built yet**. <!-- claim: everything-here-built-unless-says -->

Fennec reads at a glance, builds almost instantly, and is built to run as fast as hand-written systems code in release builds. <!-- claim: fennec-reads-glance-builds-almost -->
Everything is a plain value by default, and the compiler does the hard work. <!-- claim: everything-plain-value-default-compiler -->

## Four rules

- A name holds its own value. <!-- claim: name-holds-own-value -->
- `mut` lets a name change. <!-- claim: mut-lets-name-change -->
- To change something in a list, write to it there. <!-- claim: change-something-in-list-write -->
- `ref` lets a loop, a function or a local name change yours. <!-- claim: ref-lets-loop-function-local -->

```fennec
struct Unit:
    name: str
    health: int

def heal_all(ref units: list[Unit]):
    for ref unit in units:
        unit.health += 10

def main(stdout: Stdout):
    mut units = [Unit(name="Ana", health=50), Unit(name="Bo", health=70)]
    units[0].health -= 10
    heal_all(ref units)

    # your own value
    target = units[1]
    stdout.print(target.health + 1)
```

What's passed with `ref` has to hold all the parameter does, not only something that fits it, since the function can put in anything the parameter holds: a `list[int]` can't go where `ref items: list[int?]` does, as a `None` could be put in it, and a `Crate` can't go where `ref shape: Crate | Heap` does. <!-- claim: what-passed-with-ref-hold -->
A name declared as the whole type can, however it's narrowed where it's passed. <!-- claim: name-declared-as-whole-type -->
It's a compile error that says what could be put in. <!-- claim: compile-error-says-what-could -->

A generic type's arguments are the same on both sides wherever one goes, not only something that fits: a `shared list[int]` can't go where a `shared list[int?]` does, nor a `Sender[int]` where a `Sender[int?]` does, nor an `Inbox[int]` where an `Inbox[int | str]` does. <!-- claim: generic-type-arguments-same-both -->
A `shared` value or a channel's end is one value, read and written through every name for it, so what's put in through one name is read through the other. <!-- claim: shared-value-channel-end-one -->
That holds for a struct's own type arguments too, as a `Pool[int]` where a `Pool[int?]` goes, through a field, what's given back and another kit's functions. <!-- claim: holds-for-struct-own-type -->
A `list`, `dict`, `set`, tuple or optional is copied where it goes, so a `list[int]` still goes where a `list[int?]` does. <!-- claim: list-dict-set-tuple-optional -->
It's a compile error that says to make both the same. <!-- claim: compile-error-says-make-both -->

A local `ref target = units[target_id]` links a name to a place for several changes in a row. <!-- claim: local-ref-target-units-target -->
It lasts until its last use, inside its block. <!-- claim: lasts-until-last-use-inside -->
While it's alive, nothing else may change that container or give the name it's in a new value, and a second `ref` into it is refused, but reading it is fine and sees the change. <!-- claim: while-alive-nothing-else-may -->
Its index is worked out once, at the `ref`. <!-- claim: index-worked-out-once-ref -->
It's checked at compile time and costs nothing at run time. <!-- claim: checked-compile-time-costs-nothing -->
There's no scoped `with units[target_id] as ref target:`: a `with` takes only a source, and given anything else it's a compile error that shows `ref` or a plain change. <!-- claim: there-no-scoped-with-units -->
The one function that may return a `ref` is a type's `ref` form of `def []`, which gives a place, so `units[i].health -= 1` works on your own types too. <!-- claim: one-function-may-return-ref -->

## Plain values and handles

A plain value is a number, bool, text, bytes, `None`, an `Id`, or a tuple, list, set, dict, struct or enum made only of plain values. <!-- claim: plain-value-number-bool-text -->
It copies, compares, keys a dict or set, prints, saves and crosses to a task. <!-- claim: copies-compares-keys-dict-set -->
A handle is a function, a generator, a capability, an open resource, a channel's end or a `shared` value, and a value that holds one is a handle too. <!-- claim: handle-function-generator-capability-open -->
A handle is passed, held and used through its methods, and nothing else: comparing one, keying a dict or set by one, printing one or saving one is a compile error that says what to do instead. <!-- claim: handle-passed-held-used-through -->
A type with its own `def ==` or `def str` decides those with its own code. <!-- claim: type-own-def-or-def -->
The one exception is a `shared` value, which prints outside its lock, showing what it holds as it is now. <!-- claim: one-exception-shared-value-which -->

<!-- claim: what-each-value-can-do -->
| | `==` and keys | prints | saves | crosses to a task |
|---|---|---|---|---|
| a plain value | yes | yes | yes | yes |
| an `Id` | yes, though not `<` | yes, without its tag | yes | yes |
| a `Secret` | `==`, in constant time, but not a key | no | no | yes |
| a function | no | no | no | when everything it captures does |
| a generator | no | no | no | no |
| a capability | no | no | no | yes |
| an open resource: a file, database, transaction, connection, server or socket | no | a connection, server or socket, which write their own text | no | inside the `with` that opened it |
| a channel's end | no | no | no | yes |
| a `shared` value | no | outside its lock | no | yes |

A task given a name that holds a function capturing a generator is a compile error, as a task given the generator is. <!-- claim: task-given-function-captures-generator -->
Where the function came in through a parameter, so its type is all that's known of it, the program stops as the task is launched, saying to hand on a list. <!-- claim: function-came-through-parameter-stops -->

## What you can declare

<!-- checked as:
from std.collections import Id

struct Item:
    name: str

# a value
struct Unit:
    name: str
    health = 100 where health >= 0

# a value with cases
enum Action:
    Wait
    Attack(target_id: Id[Unit])

# a failure with cases
error SellError:
    NotFound(item: Item)
    OutOfStock(item: Item)

# what a type can do
interface Shape:
    def area(self) -> float

struct Square:
    side: float

    def area(self) -> float:
        return self.side * self.side

def largest[S: Shape](shapes: list[S]) -> float:
    return max(shape.area() for shape in shapes)

def sold(item: Item) -> Item fails SellError:
    fail .OutOfStock(item)

def main(stdout: Stdout):
    stdout.print(Unit(name="Ana"), Action.Wait, largest([Square(side=2.0)]))
    got = sold(Item(name="bolt")) except why:
        stdout.print(why)
        return
    stdout.print(got)
-->
```fennec fragment
# a value
struct Unit:
    name: str
    health = 100 where health >= 0

# a value with cases
enum Action:
    Wait
    Attack(target_id: Id[Unit])

# a failure with cases
error SellError:
    NotFound(item: Item)
    OutOfStock(item: Item)

# what a type can do
interface Shape:
    def area(self) -> float
```

There are no classes and no handle keyword. <!-- claim: there-no-classes-no-handle -->
Nearly everything you write is a `struct`, and `shared` is a type, not something you declare. <!-- claim: nearly-everything-you-write-struct -->

## Mistakes the compiler stops

<!-- checked as:
struct Unit:
    health: int

def hit(units: list[Unit], target_id: int):
    target = units[target_id]
    target.health -= 10
    # error: `target` isn't mut
    #        to change `units`: write to `units[target_id].health`

def main(stdout: Stdout):
    hit([Unit(health=5)], target_id=0)
    stdout.print("done")
-->
```fennec refused
target = units[target_id]
target.health -= 10
# error: `target` isn't mut
#        to change `units`: write to `units[target_id].health`
```

<!-- checked as:
struct Unit:
    health: int

def hit(units: list[Unit], target_id: int) -> int:
    mut target = units[target_id]
    target.health -= 10
    # error: this changes your own copy of what's in `units`, and nothing reads it
    return len(units)

def main(stdout: Stdout):
    stdout.print(hit([Unit(health=5)], target_id=0))
-->
```fennec refused
mut target = units[target_id]
target.health -= 10
# error: this changes your own copy of what's in `units`, and nothing reads it
```

<!-- checked as:
struct Unit:
    health: int

def wear(ref units: list[Unit]):
    for unit in units:
        units[0].health -= 1
    # error: you can't change `units` while looping over it
    #        use `for ref`, or loop over indexes

def main(stdout: Stdout):
    mut units = [Unit(health=5)]
    wear(ref units)
    stdout.print(units)
-->
```fennec refused
for unit in units:
    units[0].health -= 1
# error: you can't change `units` while looping over it
#        use `for ref`, or loop over indexes
```

`dict[str, int?]` is an error too: leave the key out, since not being in a dict already means missing. <!-- claim: dict-str-int-error-too -->
The same goes for optional keys and set items. <!-- claim: same-goes-for-optional-keys -->

A `match` takes every value of what it's over, or it's a compile error that says what's left, with the `case` to add. <!-- claim: match-takes-every-value-what -->
The cases count together, however deep they go: `case None:` and a case for each of an enum's cases take a `Light?`, and `case (True, _):`, `case (False, True):` and `case (False, False):` take a pair of bools. <!-- claim: cases-count-together-however-deep -->
A number or text can't be listed out, so where one is told apart, some case takes any of them, as `case _:` or `case other:` does. <!-- claim: number-text-cant-listed-out -->
A case with `if` might not be taken, so it covers nothing. <!-- claim: case-with-if-might-not -->
`case ["go", way]:` takes a list of just that many items, each fitting its own pattern, as in Python. <!-- claim: case-go-way-takes-list -->
One `*rest` among them takes the items the others leave, in a list of its own, and `*_` leaves them without a name. <!-- claim: one-rest-among-them-takes -->
So `case []:` and `case [first, *rest]:` take every list between them. <!-- claim: so-case-case-first-rest -->

A generator is used once. <!-- claim: generator-used-once -->
Passing it to a function that loops over it is its one use, and any use after that, on every way the code can go, is a compile error. <!-- claim: passing-function-loops-over-one -->
A second use the compiler can't see, like one in a later round of a loop, stops the program instead. <!-- claim: second-use-compiler-cant-see -->

<!-- checked as:
def main(stdout: Stdout):
    numbers = [1, 2, 3, 4]
    found = (n for n in numbers if n % 2 == 0)
    stdout.print(sum(found))
    for even in found:
    # error: this generator has already been used
    #        a generator can be used once: `list(...)` keeps its items to use again
        stdout.print(even)
-->
```fennec refused
found = (n for n in numbers if n % 2 == 0)
stdout.print(sum(found))
for even in found:
# error: this generator has already been used
#        a generator can be used once: `list(...)` keeps its items to use again
```

A generator that can fail, got with `?` as in `lines = file.lines()?`, stays in the function that got it, which passes its failure up. <!-- claim: generator-can-fail-got-with -->
There it can be named, built on by another generator, and looped over, `enumerate` and `zip` in a `for` loop's own included. <!-- claim: there-can-named-built-another -->
Anywhere else it's a compile error, since a written `Iterator[T]` can't fail, and `list(...)` keeps its items to use anywhere. <!-- claim: anywhere-else-compile-error-since -->
`docs/generators.md` lists each case. <!-- claim: docs-generators-md-lists-each -->

A generator function can't take a `ref` parameter, `ref self` included: it's a compile error. <!-- claim: generator-function-cant-take-ref -->
A generator runs a little at a time, after its call has given it back, so its `ref` would be held across every `yield` while the code that called it changes the same place by its own name. <!-- claim: generator-runs-little-time-after -->
Take a copy, or give back a `list` of the items. <!-- claim: take-copy-give-back-list -->

One silent mistake remains: changing a `mut` copy and then reading it, believing the list changed. <!-- claim: one-silent-mistake-remains-changing -->
A rule gets added for that only if testing shows real bugs. <!-- claim: rule-gets-added-for-only -->

## Loops

<!-- checked as:
from std.collections import Table

struct Unit:
    health: int

def main(stdout: Stdout):
    mut units = Table[Unit]()
    _ = units.add(Unit(health=2))
    names = ["Ana"]
    mut scores = [1, 2]
    for unit in units:
        stdout.print(unit)
    for ref unit in units:
        unit.health += 1
    for unit_id, unit in units.items():
        stdout.print(unit_id, unit)
    for unit_id, ref unit in units.items():
        unit.health += 1
        stdout.print(unit_id)

    for at, name in enumerate(names):
        stdout.print(at, name)
    for at, ref score in enumerate(scores):
        score += at
    stdout.print(units, scores)
-->
```fennec fragment
for unit in units: ...
for ref unit in units: ...
for unit_id, unit in units.items(): ...
for unit_id, ref unit in units.items(): ...

for at, name in enumerate(names): ...
for at, ref score in enumerate(scores): ...
```

- `enumerate` takes anything you can loop over and gives `(index, value)`. <!-- claim: enumerate-takes-anything-you-can -->
  In a loop's own line it and `zip` ask for one item at a time, so `for at, job in enumerate(inbox)` runs its body as each message comes. <!-- claim: loops-own-line-it-zip -->
  `for i, ref x in enumerate(xs)` needs `xs` to have positions, `len` and `[]`, as `for ref` does. <!-- claim: for-i-ref-x-in -->
- `for unit_id, ref unit in units.items()` changes each item of a `Table`, or each value of a dict, where it is, with its `Id` or key, which isn't `ref`. <!-- claim: for-unit-id-ref-unit -->
  The body can't change `units` itself. <!-- claim: body-cant-change-units-itself -->
  A `for ref` straight over a dict or a set is a compile error, since its keys and items are what find them. <!-- claim: for-ref-straight-over-dict -->
- A `for ref` body may read what it loops over, as in `unit.target = nearest(units, unit.at)`, and sees the item as it is now, changes made through the loop's name included. <!-- claim: for-ref-body-may-read -->
  Not built yet for your own types with positions: it holds for lists, arrays and `Table`s. <!-- claim: not-built-yet-for-your -->
  A `for ref` over `parallel(xs)` whose body reads `xs` is a compile error: its rounds run at once, and the others change `xs` as it reads. <!-- claim: for-ref-over-parallel-xs -->
- `ref` over a generator is a compile error, since its items are made one at a time and aren't anywhere to change. <!-- claim: ref-over-generator-compile-error -->
- `case .Button(ref clicks):` changes a field inside the enum a `match` statement is over, as `for ref` changes an item: `match widgets[widget_id].kind:` with `clicks += 1` in the case. <!-- claim: case-button-ref-clicks-changes -->
  The case is put back however its body ends, a failure included. <!-- claim: case-put-back-however-body -->
  So inside the case, what the `match` is over can't change another way, as what a `for ref` loops over can't: it's a compile error. <!-- claim: inside-case-what-match-over -->
- `items()` is for keyed things: a dict, a `Table`, and your own types that give `len`, `[]` and `key(i)`. <!-- claim: items-for-keyed-things-dict -->
  Not built yet for your own types. <!-- claim: not-built-yet-for-your-2 -->
- Looping over a dict gives its keys, as in Python, and `keys()`, `values()` and `items()` stay. <!-- claim: looping-over-dict-gives-keys -->
- A generator passed to a call like `sum` can read anything, but it can't change the names around it, which is a compile error. <!-- claim: generator-passed-call-like-sum -->
  Use a loop for that. <!-- claim: use-loop-for -->
- `f(ref xs[i], ref xs[j])` is always refused, since `i` and `j` may be the same, and so is `f(ref xs[0], ref xs[2])`. <!-- claim: f-ref-xs-i-ref -->
  `xs.swap(i, j)` swaps two items, counting from the end when a place is negative, as `xs[i], xs[j] = xs[j], xs[i]` does, and there's no `pair`. <!-- claim: xs-swap-i-j-swaps -->

## Copies

<!-- checked as:
struct Person:
    name: str

def main(stdout: Stdout):
    people = [Person(name="ana")]
    uppercased = [copy(person, name=person.name.upper()) for person in people]
    stdout.print(uppercased)
-->
```fennec fragment
uppercased = [copy(person, name=person.name.upper()) for person in people]
```

`copy(x, field=...)` makes a changed copy and re-runs `where` rules. <!-- claim: copy-x-field-makes-changed -->
A plain `=` covers everything else, and the compiler skips the real copy when nobody can tell. <!-- claim: plain-covers-everything-else-compiler -->
A plain parameter can't change, so passing something huge costs nothing. <!-- claim: plain-parameter-cant-change-passing -->

A nested `def`, like an arrow function, holds its own copy of each name around it that it reads, as the name is where the function is written. <!-- claim: nested-def-like-arrow-function -->
So a change to a name it reads, after it in the block it's written in, is a compile error, which says to pass the name to it as a parameter or write the function after the change. <!-- claim: change-name-reads-after-in -->
One written in a loop is written again on each turn, with what the names hold then, and one handed on holds what it read, as any value does. <!-- claim: one-written-in-loop-written -->

## Where rules

<!-- checked as:
struct Stats:
    level: int where level >= 1

def lowered(ref level: int, by: int):
    # A plain int here: Stats's rule runs when it's given back.
    level -= by

def drained(ref stats: Stats, by: int):
    # A Stats: its rule runs on this write.
    stats.level -= by

def main(stdout: Stdout):
    mut stats = Stats(level=10)
    drained(ref stats, by=2)
    # Stops here, as the call ends, if `level` is left below 1.
    lowered(ref stats.level, by=5)
    stdout.print(stats)
-->
```fennec fragment
struct Stats:
    level: int where level >= 1

def lowered(ref level: int, by: int):
    # A plain int here: Stats's rule runs when it's given back.
    level -= by

def drained(ref stats: Stats, by: int):
    # A Stats: its rule runs on this write.
    stats.level -= by

# Stops here, as the call ends, if `level` is left below 1.
lowered(ref stats.level, by=5)
```

A `where` rule belongs to its struct, and runs on every write to its field through the struct: setting the field, `+=`, a method that changes it, `copy`, and making a value. <!-- claim: where-rule-belongs-struct-runs -->
A field lent alone by `ref`, to a call or to a `for ref` loop's turn, is a plain value to whoever has it, so the rule runs when it comes back, at the end of the call or of the turn. <!-- claim: field-lent-alone-ref-call -->
A value that breaks the rule in between and is put right before then is fine, and one left broken stops the program there. <!-- claim: value-breaks-rule-in-between -->
A whole struct lent by `ref` is still a struct, and its rules run on each write, as anywhere. <!-- claim: whole-struct-lent-ref-still -->

## Sized numbers

<!-- checked as:
def main(stdout: Stdout, args: Args) fails InvalidValue:
    small = 7
    text = args[0] if len(args) > 0 else "9"
    raw = 12
    mut hash: u32 = 2166136261
    # the everyday types stay as they are: int is i64, float is f64
    count = 0
    ratio = 0.5

    # a literal takes the type it's going into, checked to fit
    speed: f32 = 1.5
    pixel: u8 = 255
    # error: 300 doesn't fit in u8
    bright: u8 = 300

    # conversions are always written
    # you know it fits: if it doesn't, that's a bug, so it stops
    byte = u8(small)
    # it came from outside: it may not fit, so it fails cleanly
    level = u8.parse(text)?
    volume = u8.from(raw)?

    # overflow stops, as it does for int, unless you say otherwise
    hash = hash.wrapping_mul(16777619)
    stdout.print(count, ratio, speed, pixel, bright, byte, level, volume, hash)
-->
```fennec refused
# the everyday types stay as they are: int is i64, float is f64
count = 0
ratio = 0.5

# a literal takes the type it's going into, checked to fit
speed: f32 = 1.5
pixel: u8 = 255
# error: 300 doesn't fit in u8
bright: u8 = 300

# conversions are always written
# you know it fits: if it doesn't, that's a bug, so it stops
byte = u8(small)
# it came from outside: it may not fit, so it fails cleanly
level = u8.parse(text)?
volume = u8.from(raw)?

# overflow stops, as it does for int, unless you say otherwise
hash = hash.wrapping_mul(16777619)
```

- There are ten: `i8`, `i16`, `i32`, `i64`, `u8`, `u16`, `u32`, `u64`, `f32` and `f64`. <!-- claim: there-ten-i8-i16-i32 -->
  `int` is `i64` and `float` is `f64`. <!-- claim: int-i64-float-f64 -->
  There's no 128-bit type and no platform-sized one, since `int` already indexes. <!-- claim: there-no-128-bit-type -->
- A literal with nothing to go by is an `int` or a `float`, as today. <!-- claim: literal-with-nothing-go-int -->
- A whole number written out is a `float` wherever one goes: `speed: float = 5`, `distance > 5`, `16.0 / 9`, `[0, 0.5, 1]` and `case 5:` over a `float`. <!-- claim: whole-number-written-out-float -->
  Only one written out is: an `int` held in a name never turns into a `float` on its own, so `speed * count` is a compile error that says to write `float(...)` around `count`. <!-- claim: only-one-written-out-int -->
  A whole number can be written in hex or binary, `0xFF8800` or `0b1010`, with `_` between digits where it helps. <!-- claim: whole-number-can-be-written -->
  A whole number too big for a `float` to hold exactly is a compile error where a `float` goes. <!-- claim: whole-number-too-big-float -->
- Mixing types, like `i32 + i64`, is a compile error that says to convert one side. <!-- claim: mixing-types-like-i32-i64 -->
  Widening is written too, as `i64(small)`, and can't fail. <!-- claim: widening-written-too-as-i64 -->
  `/` gives a `float` between integers of any one size, as between ints, and `//` keeps the size. <!-- claim: gives-float-between-integers-any -->
  Arithmetic is checked against each size, and `~` stays within an unsigned size's width. <!-- claim: arithmetic-checked-against-each-size -->
  A `u64` is unsigned on all 64 bits, and an `f32` is rounded to 32 bits after each operation and prints as the shortest text that reads back as the same `f32`. <!-- claim: u64-unsigned-all-64-bits -->
  `sum` of sized numbers gives one of their size, starting at its zero, and sets, dicts and tuples of them, literals included, hold each as its type. <!-- claim: sum-sized-numbers-gives-one -->
  `u8.from(x)?` and `u8.parse(text)?` work for every integer size, and `u64.parse` reads past the largest `int`. <!-- claim: u8-from-x-u8-parse -->
  Every integer size has `wrapping_add`, `wrapping_sub`, `wrapping_mul` and their `saturating_` twins. <!-- claim: every-integer-size-wrapping-add -->
  `examples/sized_numbers.fen` shows them. <!-- claim: examples-sized-numbers-fen-shows -->
  Not built yet: a `u64` literal above the largest `int`, and packed layout. <!-- claim: not-built-yet-u64-literal -->
- A sized integer saves as the number it is, through JSON, `std.pack` and TOML, and loads back only when the number fits: one that doesn't fails to load, naming the field, the number and what the size holds, as `` `red` 300 doesn't fit in u8, which holds 0 to 255``. <!-- claim: sized-integer-saves-as-number -->
  A `u64` saves as the whole number it is, past the largest `int` too, through JSON and `std.pack`, and TOML, whose integers stop at the largest `int`, can't hold one. <!-- claim: u64-saves-as-whole-number -->
- Every sized type checks overflow, and a check is removed only where the compiler proves it can't fire. <!-- claim: every-sized-type-checks-overflow -->
  `wrapping_` and `saturating_` methods are for when you mean it. <!-- claim: wrapping-saturating-methods-for-when -->
- `<<` is bit work, not arithmetic: it drops the bits shifted past the top on every integer type, with no check, so `200 << 1` on a `u8` is `144`. <!-- claim: bit-work-not-arithmetic-drops -->
  A count at or past the type's width stops the program, as any count outside 0 to 63 does on `int`. <!-- claim: count-past-type-width-stops -->
- Floats give the same bits on every platform. <!-- claim: floats-give-same-bits-every -->
  Arithmetic and `sqrt` are exact in IEEE 754, and `**` and the rest of `std.math`'s functions, such as `sin`, `atan2` and `log`, are computed by one library, `libm`, on arm64, x86-64, Windows and WebAssembly alike, so replays and lockstep multiplayer agree. <!-- claim: arithmetic-sqrt-exact-in-ieee -->
  Each platform's own C library rounds some of these differently in the last bit. <!-- claim: each-platform-own-c-library -->
  `round(x, places)` scales by a power of ten that's the same bits everywhere too: exact up to ten to the 22, and past that the float nearest it. <!-- claim: round-x-places-scales-power -->
  A tie goes by the number `x` really is: `round(2.675, 2)` is `2.67`, since the float written 2.675 is a little under it. <!-- claim: round-tie-goes-by-what-x-is -->
- `std.random`'s `Random(seed=...)` draws the same numbers in the same order on every platform. <!-- claim: std-random-random-seed-draws -->
  Its `n`th draw is the `n`th number of the seed's SplitMix64 sequence. <!-- claim: n-th-draw-n-th -->
  `randint(low, high)` and `choice` take a range by Lemire's method: a draw times the range's size, whose high 64 bits are the number, drawn again when the low 64 bits are below 2 to the 64 mod the size, which would bias it. <!-- claim: randint-low-high-choice-take -->
  `random()` is a draw's top 53 bits over 2 to the 53. <!-- claim: random-draw-top-53-bits -->
- Floats have one total order: NaN equals itself and sorts last, and `<` agrees with `sorted`. <!-- claim: floats-one-total-order-nan -->
  `==`, hashing, sorting and `<` all follow it. <!-- claim: hashing-sorting-all-follow -->
  Not built yet: using the compiler's "never NaN" analysis to drop that cost where a value can't be NaN. <!-- claim: not-built-yet-using-compiler -->
- `std.math`'s `Vec2`, `Vec3`, `Vec4`, `Quat`, `Mat3` and `Mat4` are `f32`, with `DVec3` and the other `D` types for doubles. <!-- claim: std-math-vec2-vec3-vec4 -->
  They're concrete types, not generic ones, and a generic version with an `f32` default could come later without breaking anything. <!-- claim: they-re-concrete-types-not -->
  A number written out goes into them as an `f32`, as in `Vec3(x=1.5) * 2`, `max(speed, 0.5)` and `case 0.5:`. <!-- claim: number-written-out-goes-into -->
  Each matches glam's own type bit for bit: `Vec3` glam's `Vec3` worked a part at a time, its `scalar-math` way, since glam's SIMD sums add in a different order on each kind of machine, and `DVec3` glam's `DVec3`. <!-- claim: each-matches-glam-own-type -->
  Numbers written out and joined by arithmetic, like `16.0 / 9.0`, go in the same way wherever one alone would, and are worked out in `f32`. <!-- claim: numbers-written-out-joined-arithmetic -->

## Fixed-size arrays

<!-- checked as:
struct Item:
    name: str

struct Mat4:
    cells: array[float, 16]            # 16 floats, held inline

struct Bag:
    slots = array[Item?, 20]()         # every slot starts as None

def main(stdout: Stdout):
    identity: array[float, 4] = [1.0, 0.0, 0.0, 1.0]
    matrix = Mat4(cells=array[float, 16]())
    stdout.print(identity, len(matrix.cells), len(Bag().slots))
-->
```fennec fragment
struct Mat4:
    cells: array[float, 16]            # 16 floats, held inline

struct Bag:
    slots = array[Item?, 20]()         # every slot starts as None

identity: array[float, 4] = [1.0, 0.0, 0.0, 1.0]
```

`array[T, N]` holds exactly `N` items where the array is, with no block of its own. <!-- claim: array-t-n-holds-exactly -->
A big one, past about 64 KiB, is kept in a block of its own instead, so it can't overflow the stack, and nothing else about it changes. <!-- claim: big-one-past-about-64-kib -->
Write one as a list of exactly `N` items where an array goes, or as `array[T, N]()`, which fills it with the item's zero: `0`, `0.0`, `False`, `""`, `None`, or a struct made from its defaults. <!-- claim: write-one-as-list-exactly -->
It indexes, loops with `for` and `for ref`, and has `len`, `in` and `==`. <!-- claim: indexes-loops-with-for-for -->
A plain `=` copies it. <!-- claim: plain-copies -->
Its size never changes, and it doesn't go where a list goes: `list(arr)` makes one. <!-- claim: size-never-changes-doesnt-go -->
A wrong count, and a position known to be outside it, are compile errors. <!-- claim: wrong-count-position-known-outside -->

## A list's room

A list's room, `capacity()`, is always at least what it holds, and `reserve(n)` makes room for at least `n` more than it holds, so adding `n` items after it never grows it. <!-- claim: room-capacity-always-least-what -->
How much room it has beyond that, and how it grows, is the runtime's to tune and can change between versions, so a program shouldn't depend on the exact number. <!-- claim: how-much-room-beyond-how -->

## Pointing at things: tables and Ids

<!-- checked as:
from std.collections import Id, Table

struct Unit:
    health: int
    target_id: Id[Unit]? = None

def hit(enemy: Unit, stdout: Stdout):
    mut units = Table[Unit]()
    unit_id = units.add(Unit(health=50))

    # may have no target, or the target may be gone
    target_id = enemy.target_id else return
    target = units.get(target_id) else return
    # sure: stops loudly if wrong
    units[unit_id].health -= 1
    stdout.print(target.health, units[unit_id].health)

def main(stdout: Stdout):
    hit(Unit(health=1), stdout)
-->
```fennec fragment
struct Unit:
    health: int
    target_id: Id[Unit]? = None

mut units = Table[Unit]()
unit_id = units.add(Unit(health=50))

# may have no target, or the target may be gone
target_id = enemy.target_id else return
target = units.get(target_id) else return
# sure: stops loudly if wrong
units[unit_id].health -= 1
```

`units.update(unit_id, value)` puts a new value at a live `Id` and gives `True`, or gives `False` if it's gone. <!-- claim: units-update-unit-id-value -->

Tables are for large, flat data. <!-- claim: tables-for-large-flat-data -->
An `Id` is an index and the tag its `add` took, so it finds the right thing or nothing. <!-- claim: id-index-tag-add-took -->

An `Id` made before a copy of a `Table` works in both copies, and one made after works only in the copy it was made in. <!-- claim: id-made-before-copy-table -->
Each `add` gives its `Id` a tag no other `Id` has, which the item's slot keeps, so an `Id` finds its item or nothing however the `Table` was copied: changed after a copy, sent to a task, read out of a lock, or put back by a failed `lock ref`. <!-- claim: each-add-gives-id-tag -->
A program never sees a tag: an `Id` doesn't print it, and two can't be ordered. <!-- claim: program-never-sees-tag-id -->

An `Id` is local to its process's `Table`. <!-- claim: id-local-process-table -->
To name something across servers, send a key of your own, like a player's name, and let each server find its own `Id` from it. <!-- claim: name-something-across-servers-send -->
An `Id` from another `Table` finds nothing. <!-- claim: id-from-another-table-finds -->

## Sharing, resources and tasks

Four questions, each with its own words: <!-- claim: four-questions-each-with-own -->

<!-- claim: question-words-can-change-mut -->

| Question | Words |
|---|---|
| Can it change? | `mut`, `ref` |
| Who's touching it? | `shared`, `lock` |
| When does it go back? | `with` |
| Who talks to whom? | `launch`, channels |

Every borrow lives in a block you can see, so there are no lifetimes to write. <!-- claim: every-borrow-lives-in-block -->
A typical game uses none of this beyond `with`: its main loop owns the world and passes `ref world` down. <!-- claim: typical-game-uses-none-beyond -->

### `shared` and `lock`

```fennec
struct Scores:
    best = dict[str, int]()

def record(scores: shared Scores, name: str, points: int):
    # one task at a time can change it
    lock ref scores:
        scores.best[name] = points

def best_of(scores: shared Scores, name: str) -> int:
    # many tasks can read it at once
    lock scores:
        return scores.best.get(name) else 0

def main(stdout: Stdout):
    shared scores = Scores()
    record(scores, "Ana", points=10)
    stdout.print(best_of(scores, "Ana"))
```

- `shared T` is a type, so it goes in fields and collections too: `dict[str, shared Room]`. <!-- claim: shared-t-type-goes-in -->
  It works on any type. <!-- claim: works-any-type -->
  That type may hold a type parameter, as `shared list[T]` in a generic struct or function. <!-- claim: that-type-may-hold-parameter -->
- A `shared` value is made in a function, usually `main`, and passed to whoever needs it, like a capability. <!-- claim: shared-value-made-in-function -->
  There's no top-level shared state, so a function's signature says what shared state it touches. <!-- claim: there-no-top-level-shared -->
- Making one from a plain value is written out, as `shared scores = Scores()`. <!-- claim: making-one-from-plain-value -->
  A plain value never becomes `shared` at a call. <!-- claim: plain-value-never-becomes-shared -->
- It's reached only inside `lock scores:`, to read, or `lock ref scores:`, to change. <!-- claim: reached-only-inside-lock-x -->
  In the block, `scores` is what it holds. <!-- claim: in-block-name-is-what-lock-holds -->
  One reached by a path takes a name for the block, `lock rooms[name] as room:` or `lock rooms[name] as ref room:`, and any other may take one too. <!-- claim: one-reached-by-path-takes-name -->
  What a `ref` holds takes a whole new value too, as a `ref` parameter does, so a `shared int` is counted with `lock ref count:` and `count += 1`. <!-- claim: s-takes-whole-new-value -->
  Any way out of the block releases it, `?`, `fail` and `return` included. <!-- claim: any-way-out-block-releases -->
  Leaving with `return`, `break` or `continue` keeps the changes made so far, and a crash, a `fail` or a `?` leaving a `lock` that takes it as `ref` undoes them, as When tasks stop or crash says. <!-- claim: leaving-with-return-break-continue -->
- **No waiting inside a lock:** no channel sends or receives, pool takes, network calls, `clock.sleep`, `parallel`, a `lend`, or the end of a `with launch`. <!-- claim: no-waiting-inside-lock-no -->
  Printing and local files are fine. <!-- claim: printing-local-files-fine -->
  Wait first, then lock. <!-- claim: wait-first-then-lock -->
  It's a compile error, traced across the whole program through calls, methods and interfaces, however many calls down the wait is. <!-- claim: compile-error-traced-across-whole -->
  A call through a function value is followed too: a function parameter called inside a lock, or handed on to one that is, is checked against what each caller passes for it, an arrow function by its body and a `def` by what it calls, and a function value whose source can't be known, like one taken from a list, is refused where it's called. <!-- claim: call-through-function-value-followed -->
- **Deadlocks can't compile.** <!-- claim: deadlocks-cant-compile -->
  No `lock` is taken inside another, below, and a `lock` naming several values takes them in a fixed order. <!-- claim: no-lock-taken-inside-another -->
  Two values the compiler can't tell apart, like two accounts from one dict, are locked together in one statement: `lock accounts[from_id], accounts[to_id] as ref source, ref target:`. <!-- claim: two-values-compiler-cant-tell -->
  Naming the same value twice in one `lock` is a bug, as an index that isn't there is: it's a compile error where the checker can see both are the same value, through the same name or the same path, and otherwise it stops the program with exit code 1, saying the `lock` takes the same `shared` value twice. <!-- claim: naming-same-value-twice-in -->
- A `lock` inside another `lock` is a compile error, however many calls down it's taken: take them together in one. <!-- claim: lock-inside-another-lock-compile -->
- The rounds of a `parallel` loop take a lock in no fixed order, so what they change under it should come out the same in any order, as a total does. <!-- claim: rounds-parallel-loop-take-lock -->
  A list each round appends to comes out in another order each run: append in a plain loop afterwards, or sort what's kept. <!-- claim: list-each-round-appends-comes -->
- There's no `shared Name:` declaration, no `with` on a `shared` value and no `def del`: each is a compile error whose help says what to write, and `fennec fix` writes what's mechanical. <!-- claim: there-no-shared-name-declaration -->
- Interfaces and function values are traced across the whole program, which is always compiled together, so nothing needs a `locks` annotation. <!-- claim: interfaces-function-values-traced-across -->
  An error names the implementation that takes the lock. <!-- claim: error-names-implementation-takes-lock -->
- A `shared` value holds plain values and other `shared` values, never something borrowed from a `with`. <!-- claim: shared-value-holds-plain-values -->
  It never holds one of its own type, and never forms a cycle, through a list or another type either, so a tree uses a `Table` and `Id`s. <!-- claim: never-holds-one-own-type -->
  It can't store a function that captures a `shared` value. <!-- claim: cant-store-function-captures-shared -->
- It's shown as what it holds, read under its lock: printed, in an f-string, by `str`, and in a failed `assert`, as `Account(total=1)`. <!-- claim: shown-as-what-holds-read -->
- A `shared` value is never compared, nor a value holding one: `==`, `!=` and `in` on one are compile errors, and so are `index`, `count` and `remove(item)` on a `list[shared T]`, and a generic's `T: Eq` given one. <!-- claim: shared-value-never-compared-nor -->
  What it holds would be read under its lock, and the answer would be old by the time it's used. <!-- claim: what-holds-would-read-under -->
  Compare where it's true, inside the lock, as `lock ana, ben:` then `ana == ben`. <!-- claim: compare-where-true-inside-lock -->
  To ask whether two are the same one, compare the keys or `Id`s they were found by. <!-- claim: ask-whether-two-same-one -->
- Inside a lock body, and in what it calls, nothing shows a `shared` value, or a value holding one, the locked one included: it would wait for a lock its own thread holds. <!-- claim: inside-lock-body-nothing-shows -->
  Use the name the lock gives, or do it after the block. <!-- claim: use-name-lock-gives-after -->
- Its memory is freed when the last holder lets go, with no cleanup code. <!-- claim: memory-freed-when-last-holder -->

### `with` and `lend`

<!-- checked as:
from std.net import NetError

def send_save(fs: Fs, net: Net, host: str) fails IoError | NetError:
    with fs.open("save.dat")? as file, net.connect(host, 9000)? as conn:
        data = file.read_text()?
        conn.write(data)?
    # both are closed here, however the block ends

def main(fs: Fs, net: Net) fails IoError | NetError:
    send_save(fs, net, host="localhost")?
-->
```fennec fragment
with fs.open("save.dat")? as file, net.connect(host, 9000)? as conn:
    data = file.read_text()?
    conn.write(data)?
# both are closed here, however the block ends
```

The end of a `with` block is where what it lent finishes: a file closes and a transaction commits. <!-- claim: end-with-block-where-what -->
A failure while finishing is the `with` statement's failure, covered by the `?` on its line, so `with fs.create(path)? as file:` covers both opening and finishing. <!-- claim: failure-while-finishing-with-statement -->
`examples/sources.fen` writes sources of its own, and `examples/files.fen` uses files: a file written goes in beside its path, synced, and takes the path's place when the block ends, and a block that fails leaves the old file. <!-- claim: examples-sources-fen-writes-sources -->
`fs.create(path, durable=False)` skips the sync. <!-- claim: fs-create-path-durable-false -->
In a task, a file's disk waits pause only that task. <!-- claim: in-task-file-disk-waits -->
SQLite's transactions are sources too, in `std.sqlite`: `with db.transaction()? as tx:` commits at the block's end and rolls back if it fails. <!-- claim: sqlite-transactions-sources-too-in -->

- `with` lends you something for the length of a block, then takes it back. <!-- claim: with-lends-you-something-for -->
  It's the only way to hold a file, socket, server or transaction open across lines. <!-- claim: only-way-hold-file-socket -->
- What it lends can't escape the block: it can't be returned, yielded, put in a failure, stored in a place made outside it, sent on a channel, put in a `shared`, or read by an arrow function kept outside it. <!-- claim: what-lends-cant-escape-block -->
  Each is a compile error. <!-- claim: each-compile-error -->
  A second name for it inside the block is fine, and so are reading it, handing it to a function and building values from what's read from it. <!-- claim: second-name-for-inside-block -->
  This holds for a struct or an enum, or a value holding one: what a source can finish at the block's end. <!-- claim: holds-for-struct-enum-value -->
  A number, text or bytes it lends, or a collection of them, is a copy and leaves as any value does. <!-- claim: number-text-bytes-lends-collection -->
  So does a channel's end, a `Channel`, `Sender` or `Inbox`, as the mailbox `with launch(...) as mailbox` lends: it's made to be handed to other tasks, and one used after its block fails with `Closed`. <!-- claim: channel-end-channel-sender-inbox -->
- A struct holding something borrowed is borrowed too, so a wrapper like `LineProtocol(conn=conn)` works inside the block and can't leak out. <!-- claim: struct-holding-something-borrowed-borrowed -->
- Several handles in one `with` open left to right and finish innermost first, as one `with` inside another. <!-- claim: several-handles-in-one-with -->
  If one fails to open, the ones already open run their `except:` cleanup. <!-- claim: if-one-fails-open-ones -->
- Brackets around everything a `with` or a `lock` names, `with (a as x, b as y):`, change nothing and let it take several lines, with a comma after the last if you like. <!-- claim: brackets-around-everything-with-names -->
  `fennec fmt` writes them when the statement is too long for one line, and gives each its own line. <!-- claim: fmt-writes-with-brackets-when-long -->
- `conn.reader()` and `conn.writer()` give a connection's read and write sides, for one task reading while another writes. <!-- claim: with-conn-split-as-reader -->
  Several names split what a source lends as a tuple, `-> with (Reader, Writer)`, as `examples/with_several.fen` does. <!-- claim: several-names-split-what-source -->
  Not built yet: `with conn.split() as reader, writer:`, which gives both. <!-- claim: not-built-yet-conn-split -->
- `with` never locks. <!-- claim: with-never-locks -->

Writing your own takes `-> with T` and one `lend`, outside any loop, that every way through it reaches unless it fails: a source that could finish without lending is a compile error, so once its call works, the caller's block runs. <!-- claim: writing-your-own-takes-with -->
Setup goes above it and cleanup below: <!-- claim: setup-goes-above-cleanup-below -->

<!-- checked as:
error DbError:
    reason: str

struct Order:
    item: str

struct Conn:
    name: str

    def begin(self) fails DbError:
        pass

    def rollback(self):
        pass

    def commit(self) fails DbError:
        pass

    def insert(self, order: Order) fails DbError:
        pass

struct Pool:
    size: int

    def take(self) -> with Conn fails DbError:
        lend Conn(name="first")

struct Transaction:
    _conn: Conn

    def insert(self, order: Order) fails DbError:
        self._conn.insert(order)?

struct Database:
    _pool: Pool

    def transaction(self) -> with Transaction fails DbError:
        with self._pool.take()? as conn:
            conn.begin()?
            # the caller's block runs here, with the transaction lent to it
            lend Transaction(_conn=conn) except:
                # the caller's block failed or crashed
                conn.rollback()
            # the caller's block succeeded: a failure here is the `with` statement's own
            conn.commit()?

def save(db: Database, order: Order, fs: Fs, data: str) fails DbError | IoError:
    # the `?` covers starting the transaction and committing it at the block's end
    with db.transaction()? as tx:
        tx.insert(order)?

    # the `?` covers opening the file and finishing it at the block's end
    with fs.create("save.dat")? as file:
        file.write_text(data)?

def main(fs: Fs) fails DbError | IoError:
    save(Database(_pool=Pool(size=1)), order=Order(item="bolt"), fs=fs, data="saved")?
-->
```fennec fragment
def transaction(self) -> with Transaction fails DbError:
    with self._pool.take()? as conn:
        conn.begin()?
        # the caller's block runs here, with the transaction lent to it
        lend Transaction(_conn=conn) except:
            # the caller's block failed or crashed
            conn.rollback()
        # the caller's block succeeded: a failure here is the `with` statement's own
        conn.commit()?

# the `?` covers starting the transaction and committing it at the block's end
with db.transaction()? as tx:
    tx.insert(order)?

# the `?` covers opening the file and finishing it at the block's end
with fs.create("save.dat")? as file:
    file.write_text(data)?
```

A file or stream fails with an `IoError`, by case: `NotFound(path)` when nothing is at the path, `PermissionDenied(path, reason)` when the system or an `Fs` narrowed with `only` or `read_only` won't allow it, `AlreadyExists(path)` when something is at the path already, and `Other(reason)` for the rest. <!-- claim: file-stream-fails-with-ioerror -->
A case holds the facts a handler would use, the path as the program gave it, and only `PermissionDenied`'s and `Other`'s `reason` are words: "the system won't allow it", or the narrowed `Fs`'s own. <!-- claim: case-holds-facts-handler-would -->
`message()` makes the sentence, as `nothing is at "save.json"`, so a failure that's handled builds none. <!-- claim: message-makes-sentence-as-nothing -->
An `Other` from a call on a path starts its `reason` with the path in quotes, as `"save.json": it's a folder, not a file`, so every failure of an `Fs` call names its path, and code passing one on needn't add it. <!-- claim: other-from-call-path-starts -->
A file's own methods, as `file.write_text`, fail with no path, since the file is all they were given. <!-- claim: file-own-methods-as-file -->
This holds on the real file system and a test's fake one. <!-- claim: holds-real-file-system-test -->
`fs.read_text_if_present(path)` and `read_bytes_if_present` give `None` when nothing is there, and fail for anything else, so a file that may not be made yet is `text = fs.read_text_if_present(path)? else ""`. <!-- claim: fs-read-text-if-present -->

`fs.create` syncs the file to disk before putting it in place, and `file.sync()?` syncs at any other point. <!-- claim: fs-create-syncs-file-disk -->
`fs.write_text` and `fs.write_bytes` do the same: the whole file is written beside the path, synced, and renamed into its place, and the rename is synced too, so neither a reader nor a crash finds half a file. <!-- claim: fs-write-text-fs-write -->
`durable=False` skips both syncs, as `fs.create`'s does, for a file that doesn't matter if the power goes: a reader still never finds half of it. <!-- claim: durable-false-skips-both-syncs -->
A device or a pipe is written where it is. <!-- claim: device-pipe-written-where -->
A file in a folder the program can't add a file to fails with `PermissionDenied`, even where the file itself could be written, since written where it is, a full disk would leave half of it. <!-- claim: file-in-folder-program-cant -->
A run killed partway leaves the file it was writing beside the path, hidden, and the next run to write in that folder clears it. <!-- claim: run-killed-partway-leaves-file -->
Closing a writer flushes it, and a failed flush fails the `with` block. <!-- claim: closing-writer-flushes-failed-flush -->
`std.io` has a `Writer` (`write`, `write_text`, `write_line`, `flush`) and a buffered `Reader` (`read_chunk`, `read_line`, `lines`), each failing with `IoError`. <!-- claim: std-io-writer-write-write -->
Files are both, a connection is both through `conn.writer()` and `conn.reader()`, which keep the network's words in a note, and `MemoryStream` is both in memory. <!-- claim: files-both-connection-both-through -->
`json`, `csv` and `pack` have `dump(value, ref out)` and `load(ref src)` beside `dumps` and `loads`. <!-- claim: json-csv-pack-dump-value -->
`stderr` is a `Writer` as it is, and standard output is one through `stdout.writer()`. <!-- claim: stderr-writer-as-standard-output -->
Standard input is a `Reader` through `stdin.reader()`. <!-- claim: standard-input-reader-through-stdin -->

- Code after `lend` runs when the caller's block succeeds, and it may fail. <!-- claim: code-after-lend-runs-when -->
  That failure becomes the `with` statement's failure. <!-- claim: failure-becomes-with-statement-failure -->
  `return`, `break` and `continue` in the caller count as success, so an early `return` still runs the cleanup, and a failing cleanup makes the function fail. <!-- claim: return-break-continue-in-caller -->
- `lend x except:` runs when the caller's block fails or crashes, and the block's own failure is the one that passes up. <!-- claim: lend-x-except-runs-when -->
  It's the one bare `except`, since cleanup doesn't handle the failure: the failure carries on up by itself, so there's nothing to name and nothing to lose. <!-- claim: one-bare-except-since-cleanup -->
  It's also the one `except` that runs for a bug, a crash, where everywhere else `except` means "failed". <!-- claim: also-one-except-runs-for -->
  With several handles, every one runs its cleanup, innermost first. <!-- claim: with-several-handles-every-one -->
  A cleanup that fails is added to the block's failure as a note, and the rest of the cleanup is skipped. <!-- claim: cleanup-fails-added-block-failure -->
  On a crash, the crash waits while the cleanups run, innermost first, and a cleanup that crashes too is said, with the first crash the one that goes on. <!-- claim: crash-crash-waits-while-cleanups -->
  On a crash, the cleanup runs as it's written, and any failure out of it is noted under the crash and ends it: a `?` anywhere, a `fail`, or a `with` inside it whose source fails. <!-- claim: crash-cleanup-runs-as-written -->
  For a failed block, a cleanup's `x = f()?` is a note too, and the rest of the cleanup is skipped. <!-- claim: for-failed-block-cleanup-x -->
  A `?` deeper in a line, on a `with` inside the cleanup, or in that `with`'s block or a `parallel` loop's, still replaces the block's failure there. <!-- claim: deeper-in-line-with-inside -->
- There's nothing for the caller to finish by hand, like a `commit()` or a `close()`, and nothing to forget. <!-- claim: there-nothing-for-caller-finish -->
- An interface can have a source, as `def transaction(self) -> with Transaction fails SqlError`. <!-- claim: interface-can-source-as-def -->
  A generic function using it, `def saved[D: Database](db: D)`, runs the source of the type it's called with. <!-- claim: generic-function-using-def-saved -->
  A method can't call one: as a method has no copy of its own for each type, calling one there is a compile error that shows the generic function to write, `def saved[D: Database](repo: Repo[D])`. <!-- claim: method-cant-call-one-as -->
- A source can't `lend` while it holds a lock it took. <!-- claim: source-cant-lend-while-holds -->
  Opening a file inside a lock is fine. <!-- claim: opening-file-inside-lock-fine -->
- A source is written outside any other function, and called by its name: one inside a function, or held as a value, is a compile error. <!-- claim: source-written-outside-any-other -->
- `for conn in parallel(server):` lends each connection to its own round's task, closed when that round ends. <!-- claim: for-conn-in-parallel-server -->
  It's a plain loop, not `for ref`, and a connection's methods take `self`. <!-- claim: plain-loop-not-for-ref -->
  A generator can't `lend` its items: there's no `Iterator[with T]`. <!-- claim: generator-cant-lend-items-there -->
- Tasks started inside a `with` may borrow what it lent, since they always end first. <!-- claim: tasks-started-inside-with-may -->
  From many tasks at once, only its read-only methods, like a server's `accept`. <!-- claim: from-many-tasks-once-only -->

### `launch` and channels

<!-- checked as:
from std.concurrent import Closed, Crashed, Inbox

struct Speakers:
    volume = 1.0

    def play(self, name: str, volume: float):
        pass

    def stop_all(self):
        pass

struct Frame:
    jumped: bool

struct Input:
    pressed = list[bool]()

    def frames(self) -> list[Frame]:
        return [Frame(jumped=pressed) for pressed in self.pressed]

enum Sound:
    Play(name: str, volume: float)
    StopAll

def audio(inbox: Inbox[Sound], speakers: Speakers):
    for sound in inbox:
        match sound:
            case .Play(name, volume): speakers.play(name, volume=volume)
            case .StopAll: speakers.stop_all()

def play(speakers: Speakers, input: Input) fails Closed | Crashed:
    with launch((inbox) => audio(inbox, speakers), stop_after=5s)? as sounds:
        for frame in input.frames():
            if frame.jumped:
                sounds.send(.Play(name="jump", volume=0.8))?

def main() fails Closed | Crashed:
    play(Speakers(), input=Input(pressed=[True, False]))?
-->
```fennec fragment
enum Sound:
    Play(name: str, volume: float)
    StopAll

def audio(inbox: Inbox[Sound], speakers: Speakers):
    for sound in inbox:
        match sound:
            case .Play(name, volume): speakers.play(name, volume=volume)
            case .StopAll: speakers.stop_all()

def play(speakers: Speakers, input: Input) fails Closed | Crashed:
    with launch((inbox) => audio(inbox, speakers), stop_after=5s)? as sounds:
        for frame in input.frames():
            if frame.jumped:
                sounds.send(.Play(name="jump", volume=0.8))?
```

- `launch` runs a function alongside you until its `with` block ends, so no task outlives the code that started it. <!-- claim: launch-runs-function-alongside-you -->
  It's only ever written as `with launch(...)`. <!-- claim: only-ever-written-as-with -->
- The arrow is the call you'd write anyway. <!-- claim: arrow-call-you-d-write -->
  `launch`'s own options, `stop_after=` and `inbox_size=`, sit outside it. <!-- claim: launch-own-options-stop-after -->
- A parameter typed `Inbox[T]` makes `launch` create the channel: the task gets the receiving end and you get the sending end, as `sounds`. <!-- claim: parameter-typed-inbox-t-makes -->
  The enum is the protocol, so you can only send real cases and the task must handle each one. <!-- claim: enum-protocol-you-can-only -->
  A task with no messages takes no inbox: `with launch(() => autosave(rooms, fs, clock))?:`. <!-- claim: task-with-no-messages-takes -->
  `as` has nothing to name there, so an `as` on one is a compile error, with a fix that takes it off where the name isn't read. <!-- claim: as-has-nothing-to-name -->
- The `?` on its line covers the task: `with launch(...)` fails with the task's errors and `Crashed`, from `std.concurrent`, where the block ends. <!-- claim: line-covers-task-with-launch -->
  Without it, a `with launch(...)` is a compile error, with a fix that adds it. <!-- claim: without-it-with-launch-error -->
  The task's call takes no `?` of its own: `launch` takes its failure as the task's own, as `except` takes one, and a `?` there is a compile error with a fix that takes it off. <!-- claim: task-call-takes-no-own -->
  `inbox_size=` is 16 unless given. <!-- claim: inbox-size-16-unless-given -->
  A task runs on the runtime's threads, with what it captured copied for it. <!-- claim: task-runs-runtime-threads-with -->
  **Not built yet:** a `yield` inside a `with launch` block, which is a compile error until a task's failure is caught where a generator's block ends (#3243). <!-- claim: not-built-yet-yield-inside -->
- Channels are always bounded, and `send` waits when one is full. <!-- claim: channels-always-bounded-send-waits -->
  Both ends are plain values, so there can be many senders and receivers. <!-- claim: both-ends-plain-values-there -->
  `send(message)` fails with `Closed`, and `send_within(message, d)` with `Closed` or `TimedOut`. <!-- claim: send-message-fails-with-closed -->
  `receive()` gives `T?`: the next message, or `None` once the channel is closed and empty. <!-- claim: receive-gives-t-next-message -->
  `receive_within(d)` gives `T? fails TimedOut`. <!-- claim: receive-within-d-gives-t -->
  This holds for `Channel`, `Inbox` and `Sender`. <!-- claim: holds-for-channel-inbox-sender -->
  A channel closes when its `with` block ends, or before, with `close()` on the `Channel` or a `Sender`: a send after it fails with `Closed`, and receivers take what's left, then `None`. <!-- claim: channel-closes-when-with-block -->
  So workers reading one queue end once its producer closes it and they've drained it, with no stop message for each. <!-- claim: workers-reading-one-queue-end -->
  A channel you set up yourself opens with a plain function, `with channel[Job](size=64) as jobs:`, as Python's `open()` is, not by calling the type: `channel[T](size)` is the only way to make one. <!-- claim: channel-you-set-up-yourself -->
  `std.concurrent` has `Channel[T]`, its ends `Inbox[T]` and `Sender[T]`, and the errors `Closed`, `TimedOut` and `Crashed`. <!-- claim: std-concurrent-channel-t-ends -->
  Each message is copied across as it's sent. <!-- claim: each-message-copied-across-as -->
- A channel's message may be optional, as `channel[int?]` or a task's `Inbox[str?]`. <!-- claim: channel-message-may-optional-as -->
  `receive()` then gives an `int??`: `None` once the channel is closed and empty, kept apart from a `None` that was sent, and `for message in inbox` goes through every message, `None`s among them. <!-- claim: receive-then-gives-int-none -->
  An optional inside a tuple, a struct or an enum is sent as any field is. <!-- claim: optional-inside-tuple-struct-enum -->
- A channel delivers each message to one receiver by default, as a work queue. <!-- claim: channel-delivers-each-message-one -->
  `to=.Every` gives every listener every message, as in `with channel[Hit](size=1024, to=.Every) as hits:`, and receiving reads the same either way, `for hit in hits`. <!-- claim: to-every-gives-every-listener -->
  With `.Every`, `send` never waits, and a listener that falls behind fails loudly, unless it asked for `when_behind=.DropOldest`. <!-- claim: with-every-send-never-waits -->
  A listener asks with `for hit in hits.listen(when_behind=.DropOldest)`. <!-- claim: listener-asks-with-for-hit -->
  `hits.inbox()` is a listener of its own too, hearing every message sent from when it's made. <!-- claim: hits-inbox-listener-own-too -->
  A plain `hits.receive()` or `receive_within` on a channel to `.Every` has no one next message to take: it's a compile error where `to=.Every` is written out and the channel is received from by the name it's lent as, and it stops the program where it runs otherwise. <!-- claim: plain-hits-receive-receive-within -->
  Loop over it, or take an inbox. <!-- claim: loop-over-take-inbox -->
  There's no separate events type. <!-- claim: there-no-separate-events-type -->
- A program stops with a report when its tasks are waiting only on each other, in every build, since a hang through channels alone can't be ruled out at compile time, and a release build would otherwise hang for good with nothing said. <!-- claim: program-stops-with-report-when -->
  It covers channel sends and receives and blocks' ends: when `main` and every task are waiting in those for good, with no time limit, the program stops with exit code 1, after what it printed, saying who waits for what, as ``main is waiting at the end of a `with launch` block, for task 2``. <!-- claim: covers-channel-sends-receives-blocks -->
  A wait with a time limit, or on anything outside the program, is never one of them, so a program that waits on a channel nothing will send to, to run until Ctrl-C ends it, is stopped at once: wait with `signals.wait()` instead. <!-- claim: wait-with-time-limit-anything -->
  Waits through a `parallel` call are caught too, at any number of threads: a call waiting for its ranges is one of the waits, and the report says each range waiting, by its call, as ``range 1 of main's `parallel` call is waiting to receive on a channel that's empty``, and a range that failed or crashed first. <!-- claim: waits-through-parallel-call-caught -->
  A run that's recorded is stopped the same way, and its recording ends with the deadlock, so its replay comes to the same one, and says it the same way; a replay that comes to a different deadlock, or one its recording didn't have, has diverged, and says so. <!-- claim: run-recorded-stopped-same-way -->
  A listener's wait on a channel to `.Every` is one of them too, when it's heard every message kept and the channel's still open: the report says it waits ``to receive as a listener of a channel to `.Every`, with nothing new for it``. <!-- claim: listener-wait-channel-every-one -->

### Pools

<!-- checked as:
from std import postgres
from std.concurrent import TimedOut
from std.net import NetError
from std.sql import SqlError

def take_orders(net: Net, entropy: Entropy) fails NetError | SqlError | TimedOut:
    with net.listen(9000)? as server:
        with postgres.connect(net, entropy, "postgres://app@db.internal/shop?pool_size=20")? as db:
            for conn in parallel(server):
                item = conn.read_line()? else continue
                with db.transaction()? as tx:
                    _ = tx.execute(t"insert into orders (item) values ({item})")?

def main(net: Net, entropy: Entropy) fails NetError | SqlError | TimedOut:
    take_orders(net, entropy)?
-->
```fennec fragment
with postgres.connect(net, entropy, "postgres://app@db.internal/shop?pool_size=20")? as db:
    for conn in parallel(server):
        item = conn.read_line()? else continue
        with db.transaction()? as tx:
            _ = tx.execute(t"insert into orders (item) values ({item})")?
```

- `postgres.connect` always lends a pool. <!-- claim: postgres-connect-always-lends-pool -->
  `pool_size=10` and `timeout=30s` unless given, as an argument or in the URL, and giving one in both is an error. <!-- claim: pool-size-10-wait-30s -->
- `with db.transaction()? as tx:` takes a connection for a transaction, and `with db.borrow()? as conn:` takes one for a block of statements. <!-- claim: with-db-transaction-as-tx -->
  When every connection is in use, the block waits up to `timeout` for one. <!-- claim: when-every-connection-in-use -->
- Each connection lives inside one keeper task's `with`, and the keeper lends it to one block at a time, so nothing can leak or be used twice. <!-- claim: each-connection-lives-inside-one -->
  The block uses the connection itself: nothing is sent to the keeper to run. <!-- claim: block-uses-connection-itself-nothing -->
- A block that fails or crashes has its connection reset before the next block gets it, and replaced if the keeper can't prove it clean, so the pool heals itself and never shrinks. <!-- claim: block-fails-crashes-connection-reset -->
- Pools are written in plain Fennec in `std.concurrent`, as `pool[T](open=..., size=10, timeout=30s)`, which `examples/std_pool.fen` shows, and `postgres.connect` lends one. <!-- claim: pools-written-in-plain-fennec -->

### When tasks stop or crash

- When a `with launch` block ends normally, the task's inbox closes and the task drains it. <!-- claim: when-with-launch-block-ends -->
  If it's still running after `stop_after`, every wait it's in is cut short, socket and stdin reads included. <!-- claim: if-still-running-after-stop -->
  A wait cut short by a stop ends the task quietly, with no failure reported, since the stop was asked for. <!-- claim: wait-cut-short-stop-ends -->
  A block that failed cuts them short at once. <!-- claim: block-failed-cuts-them-short -->
- A task's failure comes out of its `with launch` line, and a crash comes out as `Crashed`. <!-- claim: task-failure-comes-out-where -->
  A crash ends its own task, not the program, and stops its block's others as a failure does, below. <!-- claim: crash-ends-only-own-task -->
  Its report goes to standard error as it happens: the first line is `error: a task crashed: ...`, and the last says where the task was launched, or that it was serving a connection, since the program goes on. <!-- claim: report-goes-standard-error-as -->
  The HTTP server answers that request with a 500. <!-- claim: http-server-answers-request-with -->
- A task's inbox closes when the task ends, however it ends, since nothing reads it after, so a send to it fails with `Closed`. <!-- claim: task-fails-crashes-closes-inbox -->
  The inbox is the task's own: it closes then, whoever else holds it. <!-- claim: task-inbox-own-closes-when -->
- A task that fails or crashes stops its block's code at once: each wait the code is in, or comes to, is cut short, sleeps and socket and stdin reads included, and the failure comes out of the `with launch` line once the block's cleanups have run. <!-- claim: task-fails-crashes-stops-block -->
  Code that's computing runs on until it next waits. <!-- claim: code-computing-runs-on-until -->
  The block's other tasks are stopped too: one launched inside the block at once, and one launched before it as the failure passes its own block's end. <!-- claim: block-other-tasks-stopped-too -->
  What they hadn't sent by then is lost, so give each task whose results you want in full a `with launch` of its own. <!-- claim: what-they-hadnt-sent-by -->
  When more than one of a block's tasks has failed, the first launched comes out, and the others are notes on it. <!-- claim: more-than-one-block-tasks -->
  A cleanup after the stop may still wait for a second, and then its waits are cut short too. <!-- claim: cleanup-after-stop-may-still -->
  The block's end still waits for its task to end, so beside a task that never waits, the failure never comes out. <!-- claim: block-end-still-waits-task -->
- **A crash inside `lock x as ref s:` rolls back.** <!-- claim: crash-inside-lock-x-as -->
  The runtime puts back every value the block changed, in reverse order, and then releases the lock, so nobody ever sees a half-change. <!-- claim: runtime-puts-back-every-value -->
  A `fail` or `?` leaving `lock ... as ref` does too, so a write lock either finishes or has no effect, as a database transaction does, while `return`, `break` and `continue` keep the changes. <!-- claim: fail-leaving-lock-as-ref -->
  That covers one `lock` statement and all the values locked together in it, and not local variables or output. <!-- claim: covers-one-lock-statement-all -->
  To keep a change and still fail, decide inside the lock and `fail` after it. <!-- claim: keep-change-still-fail-decide -->
  There's nothing to write and no new failure type, and a lock is never left poisoned. <!-- claim: there-nothing-write-no-new -->
- **Nothing else rolls back:** outside `lock ... as ref`, a change that fails partway keeps what it changed before the failure, so `shelf["bolt"].shift(9)` failing partway still writes the part back through the type's own `def []=`, as far as it got. <!-- claim: nothing-else-rolls-back-outside -->
- The compiler saves the old value before each write in such a block, and skips the saves where it proves the block can't crash, so most lock bodies cost nothing extra. <!-- claim: compiler-saves-old-value-before -->
  Values taken out are freed when the block ends. <!-- claim: values-taken-out-freed-when -->
- Sending to a closed channel fails cleanly, and never waits. <!-- claim: sending-closed-channel-fails-cleanly -->

Not in the language: `del`, destructors, moves, lifetimes, `unsafe` and global state. <!-- claim: not-in-language-del-destructors -->
Left for when real programs need them: `select`, handles that move between tasks, and results returned from tasks. <!-- claim: left-for-when-real-programs -->

## Unions

<!-- checked as:
struct Circle:
    radius: float

    def area(self) -> float:
        return 3.14159 * self.radius * self.radius

struct Square:
    side: float

    def area(self) -> float:
        return self.side * self.side

type Shape = Circle | Square

def report(shapes: list[Shape], stdout: Stdout):
    stdout.print(sum(shape.area() for shape in shapes))   # every member has area(), so Shape does
    for shape in shapes:
        if shape is Circle:
            stdout.print(shape.radius)                     # a Circle here

def main(stdout: Stdout):
    report([Circle(radius=1.0), Square(side=2.0)], stdout)
-->
```fennec fragment
type Shape = Circle | Square

def report(shapes: list[Shape], stdout: Stdout):
    stdout.print(sum(shape.area() for shape in shapes))   # every member has area(), so Shape does
    for shape in shapes:
        if shape is Circle:
            stdout.print(shape.radius)                     # a Circle here
```

- A union mixes types that already exist, and an `enum` defines new cases. <!-- claim: union-mixes-types-already-exist -->
  Each value is held in place with its member's tag, never boxed. <!-- claim: each-value-held-in-place -->
- `if x is Circle:` narrows `x` inside the block, and `match` handles each member, checked for exhaustiveness: a case naming a member, as `case Circle(radius=_):`, narrows the subject to it inside the case. <!-- claim: if-x-is-circle-narrows -->
  A field is narrowed as a name is, so `if room.thing is Walker: room.thing.step()` works, until something on the way might have changed it. <!-- claim: field-narrowed-as-name-is -->
  After `if x is Circle: return`, `x` is what's left, the other members, and can be given where a union of just those goes. <!-- claim: after-if-x-is-circle -->
  A method every member has is the union's too, and runs the one of the type the value holds. <!-- claim: method-every-member-union-too -->
  A `with` source every member has is the union's too, and runs the source of the type the value holds: the `with` is built once for each member. <!-- claim: with-source-every-member-union -->
  Called on what `is` can't narrow, as the item of a list in `apps[0].store.opened()`, it's a compile error that says to name it first. <!-- claim: called-what-is-cant-narrow -->
- `None` is never a member: `str | None` is an error whose fix writes `str?`, and an optional union is `(A | B)?`. <!-- claim: none-never-member-str-none -->
- An optional of an optional, `T??`, forms only through generics, as `pop()` on a `list[int?]` gives, and never collapses into a `T?`: a `None` inside stays apart from nothing there. <!-- claim: optional-optional-t-forms-only -->
  Writing one by hand, anywhere a type goes, is a compile error that shows an enum naming each kind of nothing. <!-- claim: writing-one-hand-anywhere-type -->
- Failures stay separate: a function that can fail returns `-> T fails E`, never `-> T | E`. <!-- claim: failures-stay-separate-function-can -->
- A function that can fail says `fails` in its signature, so a reader sees how it can fail there. <!-- claim: function-can-fail-says-fails -->
  One that leaves it out is a compile error, and `fennec fix` writes it, as `-> str fails TooBig`, `fails IoError` for one that gives back nothing, or `fails ParseError | RangeError`. <!-- claim: one-leaves-out-compile-error -->
  `main` may leave it out, since nothing calls `main`. <!-- claim: main-may-leave-out-since -->
- A failure is always an `error` type, and `fail` takes one. <!-- claim: failure-always-error-type-fail -->
  It's handled at the call, under Failures. <!-- claim: handled-call-under-failures -->

## Named arguments

<!-- checked as:
struct Row:
    name: str

def scan(rows: list[Row], limit=8) -> list[Row]:
    return rows[:limit]

def copy_file(source: str, destination: str, overwrite=False):
    if source == destination and not overwrite:
        return

def main(stdout: Stdout):
    rows = [Row(name="a")]
    source = "a.txt"
    backup = "b.txt"
    found = scan(rows, limit=100)
    copy_file(source, backup, overwrite=True)
    stdout.print(found)
-->
```fennec fragment
def scan(rows: list[Row], limit=8) -> list[Row]:
    ...

found = scan(rows, limit=100)
copy_file(source, backup, overwrite=True)
```

- A parameter with a default is passed by name only, and a literal default gives it its type. <!-- claim: parameter-with-default-passed-name -->
  An empty collection's default is its constructor: `items = list[str]()`. <!-- claim: empty-collection-default-constructor-items -->
- When a call passes two or more arguments by position, a bare `True` or `False` among them is passed by name: it's a compile error whose fix writes the name. <!-- claim: some-positional-arguments-compile-error -->
  A call through a function value is left as it is, as a function value has no parameter names to write. <!-- claim: call-through-function-value-left -->
- Arguments without a name go before those with one, as in Python, for a function's parameters and a type's fields alike: `Three(c=3, 5)` is a compile error. <!-- claim: arguments-without-name-first -->

## Operators

<!-- checked as:
struct Vec4:
    x = 0.0

struct Duration:
    seconds: float

struct Mat4:
    columns: array[Vec4, 4]

    def *(self, other: Mat4) -> Mat4:
        return self

    def *(self, point: Vec4) -> Vec4:
        return point

struct Time:
    seconds: float

    # two moments in time give the time between them
    def -(self, other: Time) -> Duration:
        return Duration(seconds=self.seconds - other.seconds)

    # a moment minus a length of time gives an earlier moment
    def -(self, length: Duration) -> Time:
        return Time(seconds=self.seconds - length.seconds)

def main(stdout: Stdout):
    view = Mat4(columns=array[Vec4, 4]())
    model = view
    point = Vec4(x=1.0)
    deadline = Time(seconds=10.0)
    now = Time(seconds=4.0)
    world = view * model
    moved = model * point
    remaining = deadline - now
    stdout.print(len(world.columns), moved, remaining)
-->
```fennec fragment
struct Mat4:
    columns: array[Vec4, 4]

    def *(self, other: Mat4) -> Mat4:
        ...

    def *(self, point: Vec4) -> Vec4:
        ...

struct Time:
    seconds: float

    # two moments in time give the time between them
    def -(self, other: Time) -> Duration:
        ...

    # a moment minus a length of time gives an earlier moment
    def -(self, length: Duration) -> Time:
        ...

world = view * model
moved = model * point
remaining = deadline - now
```

- The binary operators are `+`, `-`, `*`, `/`, `//`, `%`, `**`, `&`, `|`, `^`, `<<` and `>>`. <!-- claim: binary-operators -->
  Each has an assigning form, which applies it to what's named and writes the result back, as in Python: `+=`, `-=`, `*=`, `/=`, `//=`, `%=`, `**=`, `&=`, `|=`, `^=`, `<<=` and `>>=`. <!-- claim: each-assigning-form-which-applies -->
- A type may define each operator once for each right-hand type, so `Mat4 * Mat4` and `Mat4 * Vec4` can both exist. <!-- claim: type-may-define-each-operator -->
- Types must match exactly, with no conversions, so there's never a best match to choose. <!-- claim: types-must-match-exactly-with -->
  `now + now` is a compile error. <!-- claim: now-now-compile-error -->
- It's for operators only. <!-- claim: for-operators-only -->
  A named function still has one meaning, so `load(path)` is always the same `load`. <!-- claim: named-function-still-one-meaning -->
- A user type gets this exactly as `std`'s types do. <!-- claim: user-type-gets-exactly-as -->
- Units of measure use it, with no new syntax: `Meters` is a struct holding a `float`, and its operators say that `Meters / Seconds` gives `Speed` and `Meters / float` gives `Meters`. <!-- claim: units-measure-use-with-no -->

## Failures

There are three outcomes. <!-- claim: there-three-outcomes -->
A missing value is `T?`, handled with `else`. <!-- claim: missing-value-t-handled-with -->
A failure is `fails E`, passed up with `?` or handled with `except`. <!-- claim: failure-fails-e-passed-up -->
A bug stops the program. <!-- claim: bug-stops-program -->

<!-- checked as:
struct Item:
    name: str

error SellError:
    NotFound(item: Item)
    OutOfStock(item: Item)

error LoadError:
    Missing(path: str)
    Damaged(path: str)

struct Shop:
    _items = dict[Item, int]()

    def sell(ref self, item: Item) -> Item fails SellError:
        count = self._items.get(item) else fail .NotFound(item)
        if count == 0:
            fail .OutOfStock(item)
        self._items[item] = count - 1
        return item

def load(path: str) -> int fails LoadError:
    if path == "":
        fail .Missing(path)
    return len(path)

def load_score(fs: Fs, path: str) -> int fails LoadError:
    text = fs.read_text(path) except why:
        fail .Damaged(path)
    return len(text)

def start(fs: Fs, stdout: Stdout, path: str, text: str) fails LoadError:
    filename = path
    word = text
    counts = {"a": 1}
    items = [3, 4]
    # pass the failure up
    value = load(path)?
    # a missing value's default
    count = counts.get(word) else 0
    # must be there: if it isn't, that's a bug, and the program stops
    first = items[0]

    # one case, on the line
    port = int.parse(text) except InvalidValue(): 8080

    # any failure, named: the block leaves or gives a value
    saved = fs.read_text(filename) except why:
        stdout.print(f"Couldn't read {filename}: {why}")
        return

    # several cases, as arms right under the name
    score = load_score(fs, path) except why:
        case .Missing(missing_path):
            stdout.print(f"no save at {missing_path}, starting from 0")
            0
        case _: fail why
    stdout.print(value, count, first, port, saved, score)

def main(fs: Fs, stdout: Stdout) fails LoadError | SellError:
    mut shop = Shop()
    sold = shop.sell(Item(name="bolt"))?
    stdout.print(sold)
    start(fs, stdout, path="save.json", text="80")?
-->
```fennec fragment
def sell(ref self, item: Item) -> Item fails SellError:
    count = self._items.get(item) else fail .NotFound(item)
    if count == 0:
        fail .OutOfStock(item)
    self._items[item] = count - 1
    return item

# pass the failure up
value = load(path)?
# a missing value's default
count = counts.get(word) else 0
# must be there: if it isn't, that's a bug, and the program stops
first = items[0]

# one case, on the line
port = int.parse(text) except InvalidValue(): 8080

# any failure, named: the block leaves or gives a value
saved = fs.read_text(filename) except why:
    stdout.print(f"Couldn't read {filename}: {why}")
    return

# several cases, as arms right under the name
score = load_score(fs, path) except why:
    case .Missing(missing_path):
        stdout.print(f"no save at {missing_path}, starting from 0")
        0
    case _: fail why
```

<!-- claim: outcome-you-write-python-missing -->

| Outcome | You write | Python |
|---|---|---|
| Missing | `else` | `d.get(key, default)` |
| Failed, pass it up | `?` | happens unseen |
| Failed, handle it | `except` | `except` |
| Fail | `fail` | `raise` |
| Bug | nothing: it stops | an uncaught exception |

- A failing call is handled at the call. <!-- claim: failing-call-handled-call -->
  There's no `Ok`, `Err` or `Result`: writing one is a compile error that says what to write instead, and `fennec fix` rewrites most of them. <!-- claim: there-no-ok-err-result -->
- `except` covers only the call it follows, which has a line of its own, below: `x = f() except ...`, `f() except ...` or `return f() except ...`. <!-- claim: except-covers-only-call-follows -->
- **One case on the line**, `except InvalidValue(): 8080`, gives a value or leaves, as `except .Gone(): return` does. <!-- claim: one-case-line-except-invalidvalue -->
  It must cover everything the call fails with, and an or-pattern can, as `except Closed() | TimedOut(): 0`. <!-- claim: must-cover-everything-call-fails -->
  When it leaves a case out, it's a compile error that names it and shows `except why:` with arms. <!-- claim: when-leaves-case-out-compile -->
- **Any failure**, `x = f() except why:`, names it. <!-- claim: any-failure-x-f-except -->
  The block gives `x` a value, or leaves with `return`, `fail`, `break` or `continue`, each checked against the function's signature. <!-- claim: block-gives-x-value-leaves -->
  On `_ = f() except why:` the block needn't give a value. <!-- claim: f-except-why-block-neednt -->
- **`why` is used on every way out.** <!-- claim: why-used-every-way-out -->
  It's used when it's read into something that goes somewhere: an argument, an f-string, a field read, or `fail why`. <!-- claim: used-when-read-into-something -->
  Being the subject of a `match` or an `is` doesn't count, and neither does `_ = why`. <!-- claim: being-subject-match-is-doesnt -->
  A `fail` of a new error inside the block carries `why` along as a note, so it counts. <!-- claim: fail-new-error-inside-block -->
  Arms that name every case needn't read it. <!-- claim: arms-name-every-case-neednt -->
- **The name after `except` is lowercase.** <!-- claim: name-after-except-lowercase -->
  `except TimedOut:` reads as Python's "catch `TimedOut`", but here it would name any failure, so a capitalized name there is a compile error: "write `except TimedOut():` to handle only `TimedOut`, or a lowercase name to handle any failure". <!-- claim: except-timedout-reads-as-python -->
  A second `except` line under the first is refused too, and points at `case` arms. <!-- claim: second-except-line-under-first -->
- **Several cases** are `case` arms directly under `except why:`, with no `match` inside. <!-- claim: several-cases-case-arms-directly -->
  The arms cover every case. <!-- claim: arms-cover-every-case -->
  An arm wider than a named case, as `case _:` is, must use `why` or `fail`. <!-- claim: arm-wider-than-named-case -->
  In a later arm, `why` holds only what the earlier arms left: after `case Finished(at):`, `case _: fail why` passes up the rest, so the function needn't say it fails with `Finished`. <!-- claim: in-later-arm-why-holds -->
  An error with cases is left out once an arm has taken each of its cases, and a guarded arm takes nothing. <!-- claim: error-with-cases-left-out -->
  `case other:` is refused there, since `why` already names the failure. <!-- claim: case-other-refused-there-since -->
  An `except` block is all arms or all statements, never both. <!-- claim: except-block-all-arms-all -->
- **On an error with cases, the type-wide pattern is refused under `except`.** <!-- claim: error-with-cases-type-wide -->
  `except IoError(): ""` would drop every disk failure by naming the type, so it's a compile error that says to name the cases or write `except why:`. <!-- claim: except-ioerror-would-drop-every -->
  An error with no cases, as `InvalidValue()`, keeps it. <!-- claim: error-with-no-cases-as -->
- **Nothing is dropped without a word.** <!-- claim: nothing-dropped-without-word -->
  There's no bare `except:` after a call, no `except _:` and no `as _`. <!-- claim: there-no-bare-except-after -->
  `_ = f()` on a call that can fail is a compile error, and `failure_of` is only for tests. <!-- claim: f-call-can-fail-compile -->
- **`else` means "otherwise"**: `if`/`else`, `a if c else b`, and a missing value's default. <!-- claim: else-means-otherwise-if-else -->
  After `else` comes a value or a statement that leaves: `else return`, `else fail E`, `else break` or `else continue`. <!-- claim: after-else-comes-value-statement -->
  `else` on a call that can fail, and `else as why:`, are compile errors whose fix writes `except`, and `except` on a plain optional is a compile error that shows `else`. <!-- claim: else-call-can-fail-else -->
- **On `T? fails E`**, `?` or `except` takes the failure off, and then `else` takes the `None` off: `user = db.find_user(name)? else return "Nobody here"`. <!-- claim: t-fails-e-except-takes -->
  An `else` for the call's own result on the same line as its `except` is refused, with the two-line form shown. <!-- claim: else-for-call-own-result -->
  An `else` inside the handler's value, as in `except InvalidValue(): 80 if secure else 8080`, is the conditional `else` and is fine. <!-- claim: else-inside-handler-value-as -->

<!-- checked as:
from std.log import Log

struct User:
    name: str

error LookupError:
    reason: str

struct Users:
    names = list[str]()

    def find_user(self, name: str) -> User? fails LookupError:
        if len(self.names) == 0:
            fail LookupError(reason="no database")
        if name in self.names:
            return User(name=name)
        return None

def greet(db: Users, log: Log, name: str) -> str:
    found = db.find_user(name) except why:
        log.error(f"couldn't look up {name}: {why}")
        return "Sorry, try again in a minute."
    user = found else return f"Nobody here is called {name}."
    return f"Hello, {user.name}."

def main(stdout: Stdout):
    stdout.print(greet(Users(names=["Ana"]), log=Log(out=stdout), name="Ana"))
-->
```fennec fragment
found = db.find_user(name) except why:
    log.error(f"couldn't look up {name}: {why}")
    return "Sorry, try again in a minute."
user = found else return f"Nobody here is called {name}."
```

- **A call that can fail gets its own line.** <!-- claim: call-can-fail-gets-own -->
  It's the whole right side, a bare call, or `return`'s value, unless it has `?` or `.expect("reason")`, which nest anywhere: `total = parse(a)? + parse(b)?`. <!-- claim: whole-right-side-bare-call -->
  Anywhere else, as an argument or an operand, it's a compile error that shows the split onto two lines. <!-- claim: anywhere-else-as-argument-operand -->
- **A `with` or `for` line takes only `?`.** <!-- claim: with-for-line-takes-only -->
  To handle a failed open or commit in place, put the `with` in a function of its own and handle that call. <!-- claim: handle-failed-open-commit-in -->
- `f().expect("reason")` crashes on purpose, with that reason, for a call that can't fail here. <!-- claim: f-expect-reason-crashes-purpose -->
  It's not a way to handle a failure: it says there isn't one. <!-- claim: not-way-handle-failure-says -->
  The reason has to say something: `.expect("")` is a compile error, "say why this can't fail". <!-- claim: reason-say-something-expect-compile -->
- `try` isn't a keyword. <!-- claim: try-isnt-keyword -->
  It's reserved only so `try:` can be a compile error that shows `except` after the call. <!-- claim: reserved-only-try-can-compile -->
- `T fails E` is made only by the runtime, as for the results of parallel work, and read only through `?` and `except`. <!-- claim: t-fails-e-made-only -->
  What can fail is never a plain value: holding it in a name, printing it, comparing it, putting it in a collection or handing it on is a compile error. <!-- claim: what-can-fail-never-plain -->
  `.expect("reason")` and `assert ... fails` read it too, and an arrow function may pass it up with `?`, as `failure_of(() => load(path)?)` takes it. <!-- claim: expect-reason-assert-fails-read -->
- There's no `exit()`. <!-- claim: there-no-exit -->
  `fail` out of `main` prints the failure to stderr and exits with code 1. <!-- claim: fail-out-main-prints-failure -->
  `main` may also return an `int` as the exit code. <!-- claim: main-may-also-return-int -->
  Nothing else can end the process. <!-- claim: nothing-else-can-end-process -->
- A failure passes up only with `?`, so every place one can is marked: `return load(path)` in a function that fails is a compile error, and `fennec fix` adds the `?`. <!-- claim: failure-passes-up-only-with -->
  An arrow function is held to it too: `failure_of(() => load(path)?)`, whose `?` passes the failure up as the arrow's own, not the function's around it. <!-- claim: arrow-function-held-too-failure -->
  The one arrow that isn't is the task `launch` is given, whose failure `launch` takes. <!-- claim: one-arrow-isnt-task-launch -->
  An arrow that can fail is refused where a builtin takes a function it calls, as `sorted`'s `key=`, which nothing there expects to fail. <!-- claim: arrow-can-fail-refused-where -->
  One a builtin keeps as a value, as `append` into a `list[() -> int fails Shut]`, goes where its type does. <!-- claim: one-builtin-keeps-as-value -->
- A `parallel` call runs its rounds at the same time, so one round's sends, sleeps and waits overlap another's. <!-- claim: parallel-call-runs-rounds-same -->
  It goes straight in the `for` or comprehension whose rounds it runs, or in a `sum`: anywhere else, as in `kept = parallel(items)`, it's a compile error, since nothing there would run at once. <!-- claim: goes-straight-in-for-comprehension -->
  `for i, item in enumerate(parallel(items))` gives each round its item's position, and so does `for i, ref item`. <!-- claim: enumerate-parallel-gives-each-round -->
- `?` means the same everywhere, `parallel` included: a failure in one round passes up out of the loop once the other rounds stop. <!-- claim: means-same-everywhere-parallel-included -->
  To let one piece fail alone, handle it in the body with `except why:`. <!-- claim: let-one-piece-fail-alone -->
  A crash in a round is a crash of the code that made the call, and its report says the calls the crash left in the round before the caller's. <!-- claim: crash-in-round-is-callers -->
  `break` stops new rounds from starting and lets the running ones finish, and a failure passing up cuts them short, like a failed `launch`. <!-- claim: break-stops-new-rounds-from -->
  A `return` or `yield` in a round, written as a statement or in an `except` arm, is a compile error: `parallel` runs its rounds at once, so one can't leave the function while the others run. <!-- claim: return-in-round-written-as -->
  A round can't change what's outside it either, in a loop or a comprehension, since the others run beside it: `sum(...)`, or a list of what each round gives, takes the place of a total each would add to. <!-- claim: round-cant-change-what-outside -->
  `continue` ends a round, and the other rounds go on. <!-- claim: continue-ends-round-other-rounds -->
  That goes for every form: a body with `break` or `continue`, a `for ref` one that can fail, a comprehension or `sum` with an `if`, and one that makes a set or a dict. <!-- claim: every-form-runs-at-once -->
  What a comprehension keeps comes in the items' order, and a dict given a key twice holds the later item's value, as without `parallel`. <!-- claim: what-comprehension-keeps-comes-in -->
  **Not built yet:** a generator over `parallel` whose items wait, as for a message, or can fail works them out one after another, so an item that waits for another waits forever (#3210). <!-- claim: not-built-yet-generator-over -->
  Each connection a server lends closes when its round ends, however it ends. <!-- claim: each-connection-server-lends-closes -->
  `server.serve(handler)` turns a handler's failure into a 500, in plain Fennec: the answer says only `the server couldn't answer this request`, and the connection and the server carry on. <!-- claim: server-serve-handler-turns-handler -->
  The failure, with the request's method and path, is an error in the server's `log=` when it's given one, and otherwise written to standard error as the runtime writes a crash's report, on one line, its control characters escaped and cut at about a thousand characters. <!-- claim: failure-with-request-method-path -->
- `router.get("/notes/{id}", show_note)`, and `post`, `put`, `patch` and `delete`, add a route to a `std.net` `Router`, checked where it's written. <!-- claim: router-get-notes-id-show -->
  The path is written out, starts at `/`, and names each parameter once, as a whole segment like `{id}`, at most eight. <!-- claim: path-written-out-starts-names -->
  The handler takes the `Request`, then each parameter by name in any order, as a `str`, an `int` or a sized int, and gives back a `Response`. <!-- claim: handler-takes-request-then-each -->
  An arrow's parameters are `str`. <!-- claim: arrow-parameters-str -->
  A parameter that doesn't read as its type, as `abc` for an `int` or `300` for a `u8`, answers 404, as a path no route has. <!-- claim: parameter-doesnt-read-as-type -->
  A handler can't fail: it handles its failures and answers every request. <!-- claim: handler-cant-fail-handles-failures -->
  Two routes on one router in one function are refused when they're the same route, or when they call a parameter in the same place by two names. <!-- claim: two-routes-one-router-in -->
  Each is written in as `router.handle("GET /notes/{id}", ...)`, which reads the parameters by place. <!-- claim: each-written-in-as-router -->
  `server.serve` takes one handler type, `(Request) -> Response fails E`, so a router is served as `server.serve((request) => router.respond(request))`. <!-- claim: server-serve-takes-one-handler -->
- Ignoring a returned value is an error, with `_ = call()` to discard one. <!-- claim: ignoring-returned-value-error-with -->
  So is one on the last line of a function that gives nothing back, as `line.pop()` under `def shorten(ref line: list[int]):`. <!-- claim: one-on-last-line-of-function -->
- `.Case` is required when the type is known, in values and in `case` patterns; `fennec fix` writes it. <!-- claim: case-required-when-type-known -->
- When a union's types share a case name, as `IoError | NetError` both have `NotFound` and `Other`, `.NotFound` is a compile error that names both types, and the fix writes `IoError.NotFound()`. <!-- claim: when-union-types-share-case -->
  The help shows each type's form. <!-- claim: help-shows-each-type-form -->
  Not built yet: the fix itself. <!-- claim: not-built-yet-fix-itself -->
- An error carries notes, a `list[str]`, as Python's exceptions do: `failure.add_note(text)` adds one, and `failure.notes()` reads them. <!-- claim: error-carries-notes-list-str -->
  A `lend x except:` cleanup that fails as its block fails adds its failure to the block's as a note, as `with` and `lend` says, so neither is lost, and `main` prints each note under its failure. <!-- claim: lend-x-except-cleanup-fails -->
- **Every error has words, `failure.message()`**, and so does a `fails A | B`, which gives the words of the one it holds. <!-- claim: every-error-words-failure-message -->
  An error writes them with `def message(self) -> str`. <!-- claim: error-writes-them-with-def -->
  One that doesn't gives the failure as it prints, as `SellError.OutOfStock(item="apple")`. <!-- claim: one-doesnt-gives-failure-as -->
  They're made when they're asked for: nothing is kept in the failure for them. <!-- claim: they-re-made-when-they -->
  A field named `message` is an ordinary field. <!-- claim: field-named-message-ordinary-field -->
  Every error and every `fails A | B` meets a bound asking for `def message(self) -> str`, or `def notes(self) -> list[str]`, whether it writes its own or has the language's. <!-- claim: every-error-every-fails-a -->
  Every error in `std` writes `def message`, so printing one of them prints its words, as `"seven" isn't an int` for an `InvalidValue`. <!-- claim: every-error-in-std-writes -->
- **Printing a failure prints its words**: `stdout.print(why)`, `f"{why}"` and `str(why)`. <!-- claim: printing-failure-prints-words-stdout -->
  Inside another value, as a list, it shows as it is, and `repr(why)` always gives it as it is, as `repr(text)` gives text in quotes. <!-- claim: inside-another-value-as-list -->
  When `main` fails, it prints the words, then the failure as it is on the next line, or the failure once when it has no words of its own. <!-- claim: when-main-fails-prints-words -->
  It points at where the failure started, the `fail` or the call into std that failed, and names the calls it passed up through to `main`, whether it was one error or one of a set. <!-- claim: points-where-failure-started-fail -->
- **An error's words come only from `def message`.** <!-- claim: error-words-come-only-from -->
  A `def str` on an error is a compile error whose help writes `def message`, and a `def message` that takes more than `self`, or doesn't give back a `str`, is one too. <!-- claim: def-str-error-compile-error -->
  `why.message` on an error with no field of that name is a compile error whose fix writes `why.message()`. <!-- claim: why-message-error-with-no -->
- **A new failure raised inside `except` carries the words of the one handled as a note**, as Python's `raise ... from why` keeps its cause, and `notes()` reads it: under `except why:` and under `except Case():` alike. <!-- claim: new-failure-raised-inside-except -->
  A failure is new unless it was made already: read from a name that holds one, or from one by a method of its own, as `why.with_note(...)` is. <!-- claim: failure-new-unless-made-already -->
  So `fail Wrapped(...)`, `fail Wrapped(...).with_note(...)`, a helper's result and `.Disk(why)` are new, and each side of `a if c else b` is judged on its own. <!-- claim: fail-wrapped-fail-wrapped-with -->
  `fail why` and `fail why.with_note(...)` raise the same failure, and carry what it had. <!-- claim: fail-why-fail-why-with -->
  A `fail` of a failure made already that isn't `why`, with `why` unused before it, is refused, as a `return` there is. <!-- claim: fail-failure-made-already-isnt -->
- **`why.with_note(text)` gives a copy of the failure carrying one more note**, for saying what was going on as it passes up: `fail why.with_note(f"while loading {path}")`. <!-- claim: why-with-note-text-gives -->
  `add_note` changes a failure held in a mut name. <!-- claim: add-note-changes-failure-held -->
- `fails A | B` combines failures from different places: `?` passes any of them up as it is, and a function type can say it too, as in `(str) -> int fails ParseError | RangeError`. <!-- claim: fails-a-b-combines-failures -->
- A function that can't fail goes where one that `fails E` is wanted, as a handler that can't fail goes where a server takes `(Request) -> Response fails E`: given by name or as an arrow, for a parameter, a field or what's given back. <!-- claim: function-cant-fail-goes-where -->
  A generic's `E` is then nothing, so a call to it that gives back `T fails E` gives a plain `T`, and an `except` on it is refused as on any call that can't fail. <!-- claim: generic-e-then-nothing-call -->
  Inside the generic, `?` and `except` on a call through it stay as they're written, and do nothing. <!-- claim: inside-generic-except-call-through -->
  It goes only where it's copied: what's passed with `ref` has to hold all its parameter does, so a `list[() -> int]` can't go where `ref list[() -> int fails E]` does, since a function that fails could be put in it. <!-- claim: goes-only-where-copied-what -->
- A test checks a failure with `assert load(text) fails Oops(line=3)`. <!-- claim: test-checks-failure-with-assert -->
  The right side is a `case` pattern of what it fails with, `Oops()` matching any `Oops`. <!-- claim: right-side-case-pattern-what -->
  A failed one says what really happened: "it gave Config(...)" <!-- claim: failed-one-says-what-really -->
  or "it failed with Oops(line=4)". <!-- claim: failed-with-oops-line-4 -->
  It's only for `assert`: `fails` in an `if` is a compile error that points at `except why:`. <!-- claim: only-for-assert-fails-in -->
  `failure_of(() => load(text)?)` gives a test the failure itself, or `None`, to look at more closely. <!-- claim: failure-of-load-text-gives -->
  It's only for tests: anywhere else, a helper a test calls included, it's a compile error that points at `except why:`, which names a failure where it happens. <!-- claim: only-for-tests-anywhere-else -->
- A one-line `x if condition else y` and a missing value's `else` can't share an expression without parentheses, since `ports.get(name) else 80 if given else 8080` reads two ways: write `ports.get(name) else (80 if given else 8080)`, or give one of them its own line. <!-- claim: one-line-x-if-condition -->
  `fennec fix` writes the parentheses the way it's read. <!-- claim: fennec-fix-writes-parentheses-way -->
- Several values with commas between them are a tuple after `return`, and where several names or places are given one each: `return low, high` gives two values, and `front, back = back, front` swaps two. <!-- claim: several-values-with-commas-between -->
  Items and fields go on the left as names do, mixed as you like: `items[0], items[1] = items[1], items[0]` swaps two items, and `self.x, self.y = self.y, 0` moves a value along. <!-- claim: items-fields-go-left-as -->
  Every value is worked out before anything changes, then each goes in its own place, left to right, as in Python. <!-- claim: every-value-worked-out-before -->
  A place found by what its own line has just set is a compile error, as in `at, items[at] = 3, "x"`, and so is one place given two values. <!-- claim: place-found-by-what-own -->
  Brackets around them say the same, and `fennec fmt` takes them out, but it keeps them around a choice or a fallback, and writes them around values too long for one line. <!-- claim: brackets-around-them-say-same -->
  A tuple kept under one name has its brackets, `point = (3, 4)`, since `point = 3, 4` is easy to write by mistake. <!-- claim: tuple-kept-under-one-name -->
- `items * n` gives a new list of the items `n` times over, so `[0] * 100` is a hundred zeros. <!-- claim: items-n-gives-new-list -->
  Each is a copy of its own, so `[[0] * 3] * 2` is a grid whose rows change on their own. <!-- claim: each-copy-own-0-3 -->
- `groups.setdefault(key, []).append(item)` adds to the list in the dict, as in Python, which puts the `[]` there first when the key is missing. <!-- claim: groups-setdefault-key-append-item -->
  So a line that starts with `setdefault` changes the dict's own value, by a method, an item or a field of it. <!-- claim: so-line-starts-with-setdefault -->
  Anywhere else `setdefault` gives a copy, as every call does, so changing what it gives there is a compile error. <!-- claim: anywhere-else-setdefault-gives-copy -->
- Taking from an empty collection gives `None`: `list.pop()` returns `T?`, as a queue's `pop` does, so draining one reads `next = todo.pop() else break`. <!-- claim: taking-from-empty-collection-gives -->
  `pop(at)` gives `None` for a position that isn't there, as every method that can miss does, where `items[at]` stops the program. <!-- claim: pop-at-gives-none-position -->
  A dict's `pop(key)` gives `V?` the same way: the value, or `None`, so `if ages.pop(name) is None:` asks whether it was there, where `ages[key]` stops the program. <!-- claim: dict-pop-key-gives-v -->
  A list's and a set's `remove(item)` give `T?` the same way, never stopping on what isn't there. <!-- claim: list-set-remove-item-give -->
  `discard(x)` takes it out if it's there and gives nothing, on all three, for a line that only takes something out: `items.remove(x)` on a line of its own is refused, since nothing uses what it gives back, and the fix writes `discard`. <!-- claim: discard-x-takes-out-if -->
  `items.get(at)` gives `T?` for a position that may not be there, counting from the end when it's negative as `items[at]` does. <!-- claim: items-get-at-gives-t -->
  `items.insert(at, x)` counts the same way, so `-1` puts `x` before the last item, and a place before the first item or past the end stops the program. <!-- claim: items-insert-at-x-counts -->
- `if x is not None:` lets `x` be read as what it holds, inside the block, and so does a field path, as `holder.cell`. <!-- claim: if-x-is-not-none -->
  A path stays checked until something could change it: an assignment to it or to what holds it, a `ref` call given what holds it, or a method taking `ref self` on what holds it. <!-- claim: path-stays-checked-until-something -->
  A change inside it, as `holder.cell.health += 1`, or to a field beside it leaves it checked. <!-- claim: change-inside-as-holder-cell -->
  Reading it as checked after it might have changed is refused, with a note pointing at the line. <!-- claim: reading-as-checked-after-might -->
  A lock, a `yield` or a task can't change it: nothing else can reach a local's fields, and a `shared` value's are reached only inside its lock. <!-- claim: lock-yield-task-cant-change -->
- `std`'s errors have cases wherever callers would treat them differently. <!-- claim: std-errors-cases-wherever-callers -->
  `IoError` has `NotFound`, `PermissionDenied`, `AlreadyExists` and `Other`, built. <!-- claim: ioerror-notfound-permissiondenied-alreadyexists-other -->
  When `std` finds itself comparing an `Other`'s text, it adds a case. <!-- claim: when-std-finds-itself-comparing -->
- Text is read as a number with `int.parse(text)`, `float.parse(text)` and each sized number's own, as `f32.parse(text)` and `u8.parse(text)`, which fail with `InvalidValue`. <!-- claim: text-read-as-number-with -->
  `f32.parse` reads the text straight to the nearest `f32`, rounded once. <!-- claim: f32-parse-reads-text-straight -->
  A conversion `T(x)` never `fails`: `int("4")`, `float(text)` and `f32("1.5")` are compile errors that show `.parse`. <!-- claim: conversion-t-x-never-fails -->
  A conversion that doesn't fit is still a bug that stops, as `u8(300)` does. <!-- claim: conversion-doesnt-fit-still-bug -->
  So does `f32(x)` of a finite float past an `f32`'s largest, while rounding to the nearest `f32` is silent and NaN and infinity convert as themselves. <!-- claim: f32-x-finite-float-past -->
  Arithmetic on `f32`s that goes past the largest gives infinity, as a float's does. <!-- claim: arithmetic-f32-goes-past-largest -->
  `std.math.NAN` is the one NaN, and `std.math.INFINITY` infinity, for where one was made from text. <!-- claim: std-math-nan-one-nan -->
  `float.parse` reads `"nan"` and `"inf"` as Python's and Rust's do. <!-- claim: float-parse-reads-nan-inf -->
  `fennec fix` makes the fix for `int(text)` and `float(text)`, and the help for `f32(text)` and the sized ints shows their own `.parse`. <!-- claim: fennec-fix-makes-fix-for -->

## Functions

```fennec
def total(prices: list[float]) -> float:
    return sum(prices)

def describe(items: list[str]) -> str:
    # a block after `x =` ends with its value
    size = match len(items):
        case 0: "empty"
        case 1: "one"
        case _: "many"
    return f"{size} ({len(items)})"

def main(stdout: Stdout):
    stdout.print(total([1.5, 2.5]), describe(["apple"]))
```

- Every `def` that gives back a value says `return`. <!-- claim: every-def-gives-back-value -->
  A bare value at the end of a `def` is a compile error, "a `def` gives its value with `return`", and `fennec fix` adds it. <!-- claim: bare-value-end-def-compile -->
  `return match x:` gives a `match`'s value, as `return f() except why:` does. <!-- claim: return-match-x-gives-match -->
- A block after `x =`, as `x = match`, `x = lock` and `x = f() except why:` are, ends with its value. <!-- claim: block-after-x-as-x -->
  A `return` in it leaves the function, so this compiles and skips the line after it whenever the types match: <!-- claim: return-in-leaves-function-compiles -->

<!-- checked as:
from std.log import Log
from std.time import Instant

struct Settings:
    opened_at: Instant? = None

def load_saved(fs: Fs) -> Settings fails IoError:
    _ = fs.read_text("settings.json")?
    return Settings()

def load_settings(fs: Fs, log: Log, clock: Clock) -> Settings:
    mut settings = load_saved(fs) except why:
        log.warn(f"settings.json is damaged: {why}")
        # meant: use the defaults and carry on, but this leaves the function
        return Settings()
    settings.opened_at = clock.now()
    return settings

def main(fs: Fs, clock: Clock, stdout: Stdout):
    stdout.print(load_settings(fs, log=Log(out=stdout), clock=clock))
-->
```fennec fragment
def load_settings(fs: Fs, log: Log, clock: Clock) -> Settings:
    mut settings = load_saved(fs) except why:
        log.warn(f"settings.json is damaged: {why}")
        # meant: use the defaults and carry on, but this leaves the function
        return Settings()
    settings.opened_at = clock.now()
    return settings
```

Write the block's value as its last line, `Settings()`. <!-- claim: write-block-value-as-last -->
`fennec fix` never adds a `return` inside such a block. <!-- claim: fennec-fix-never-adds-return -->
- `len` is a builtin, like `sum` and `sorted`: `len(items)`, as in Python. <!-- claim: len-builtin-like-sum-sorted -->
  `len(x)` calls a type's `def len(self) -> int`, as `str(x)` calls `def str` and `x in xs` calls `def in`. <!-- claim: len-x-calls-type-def -->
  These can't fail, and neither can `def []=`, `def ==` or `def <`: where they're called there's no place for a `?` or an `except`. <!-- claim: these-cant-fail-and-neither -->
  `x.len()` and `x.abs()` on a value are compile errors whose fix writes `len(x)` and `abs(x)`. <!-- claim: x-len-x-abs-value -->
- A function a field holds is called as a method is: `button.on_click(3)`, where `on_click: (int) -> str` is a field of `Button`. <!-- claim: function-field-holds-called-as -->
  One that may be missing is `((int) -> str)?`, and is called once it's been checked, as `if button.on_hover is not None:`. <!-- claim: one-that-may-be-missing -->
  A type's method can't take the name of one of its fields, so `button.on_click(3)` means one thing. <!-- claim: type-method-cant-take-name -->
- A function on a type is called with its brackets, even one that takes nothing: `Vec3.zero` is a compile error whose fix writes `Vec3.zero()`, and a name after a type without them is one of its cases, as `Light.Green`. <!-- claim: function-on-type-called-its-brackets -->
- A function goes where its type does, as `doubled` in a `list[(int) -> int]`, and one with type parameters or a `ref` parameter, which no function's type says, is only called by its name. <!-- claim: function-goes-where-its-type -->
  The type of one that gives nothing back ends in `nothing`, as `(str) -> nothing`. <!-- claim: type-one-gives-nothing-back -->
- A value is shown by the name its type is written with, never with type arguments: a generic struct prints as `Holder(item=3)`, not `Holder[int](item=3)`, and a generic enum's case as `Choice.Picked(value=7)`, in `print`, an f-string, `str()` and a failed `assert`. <!-- claim: value-shown-name-type-written -->
- `abs` is a builtin the same way: `abs(x)` for the numeric types, and for any type with `def abs(self) -> Self`, which `abs(x)` calls. <!-- claim: abs-builtin-same-way-abs -->
  Not built yet: `abs(x)` on the sized numbers. <!-- claim: not-built-yet-abs-x -->
- These names are reserved, and naming a local, a function, a type, a constant, a type parameter or an import's `as` after one is a compile error that suggests another name: the builtins `len`, `abs`, `sum`, `sorted`, `min`, `max`, `range`, `enumerate` and `zip`, and the built-in types `int`, `float`, `bool`, `str`, `bytes`, `list`, `dict`, `set`, `array` and the ten sized numbers. <!-- claim: these-names-reserved-naming-local -->
  That's the whole list: a builtin added later comes with a `fennec fix` rename. <!-- claim: whole-list-builtin-added-later -->
  The error says a name to take instead, as `total` for `sum`, and `fennec fix` renames a local to it through its function. <!-- claim: error-says-name-take-instead -->
  A parameter can't take one either, since inside its function it would hide the builtin. <!-- claim: parameter-cant-take-one-either -->
  Fields and methods may, and a field may use a keyword too, as a method can't. <!-- claim: fields-methods-may-as-they -->
- A builtin that isn't reserved, like `round`, `copy` or `reversed`, can name a program's own function, and that function is the program's alone: the standard library's code and a dependency's still call the builtin. <!-- claim: builtin-isnt-reserved-like-round -->
  The standard library's own helpers and constants are its own too, so a program's `padding` or `MOST_ROUTE_PARAMETERS` changes nothing std does, and a program reaches std's exported constants, like `math.INFINITY`, only by importing them. <!-- claim: standard-library-own-helpers-constants -->
- A name with two underscores in a row, like `conn__lend1`, is the compiler's: a name written by hand with them is a compile error that suggests it with one, wherever a name goes, an f-string's braces included. <!-- claim: name-with-two-underscores-in -->
  Text in a string is text. <!-- claim: text-in-string-text -->
  A program type's method, or a function written inside another, can't take a name the standard library's own functions have, like a `struct path`'s `is_device`. <!-- claim: program-type-method-function-written -->
- `case` is reserved too, since it starts an arm under `except why:`. <!-- claim: case-reserved-too-since-starts -->
- There's no cap on how many keywords Fennec has. <!-- claim: there-no-cap-how-many -->

## Visibility

```fennec
## A player's score.
export struct Score:
    ## Points so far.
    points = 0
    # seen only by code in this file
    _best = 0

## The highest of the scores.
export def best(scores: list[Score]) -> int:
    return max(score.points for score in scores)
```

- `export` marks what other kits can use, and goes on top-level types and functions only. <!-- claim: export-marks-what-other-kits -->
  Without it, a name is private to its kit, and inside a kit every file sees everything. <!-- claim: without-name-private-kit-inside -->
  There's no `pub`: a name is kit-private unless it's `export`ed. <!-- claim: there-no-pub-name-kit -->
- A `_name` field or method of a type is private to the file that declares its type. <!-- claim: name-field-method-type-private -->
  Code written in that file reads, sets and calls it, builds the type with it and matches it in a `case`: the type's methods, the file's functions and other types, an `extend` written there and the tests written there. <!-- claim: code-written-in-file-reads -->
  Code in any other file can't, in the same kit or another. <!-- claim: code-in-any-other-file -->
  Tests get no special access: a test in the file has the file's, and one anywhere else has none. <!-- claim: tests-get-no-special-access -->
  What the language writes for a type takes only its public fields, as code in another file would: printing it shows them alone, saving leaves `_` fields out and loading gives them their defaults, as `@skip` does, and `fields(T)` passes them over. <!-- claim: what-language-writes-for-type -->
  A type with a `_` field and no default can't be loaded, unless it writes its own `deserialize`. <!-- claim: type-with-field-no-default -->
- Everything exported has a `##` doc comment above it, its fields included: `fennec lint`, which has no off switch, says so where one is missing. <!-- claim: everything-exported-doc-comment-above -->
- A top-level name never starts with `_`, since it's already private to its kit. <!-- claim: top-level-name-never-starts -->
  That's a compile error, and `fennec fix` renames it everywhere. <!-- claim: compile-error-fennec-fix-renames -->
  The standard library follows the same rule. <!-- claim: standard-library-follows-same-rule -->
- Other kits match an exported type's fields by name: `case Score(points=p)`, `case Point(x=a, y=_)`, or `case Score()` to match it without reading a field. <!-- claim: other-kits-match-exported-type -->
  Matching another kit's type by position is a compile error, and `fennec fix` adds the names. <!-- claim: matching-another-kit-type-position -->
  A kit's own code can still match by position, and cases with no fields, like `.Wait`, are unchanged. <!-- claim: kit-own-code-can-still -->
- Fields with defaults come after the ones without, in a `struct`, an `error` and an enum case, as parameters with defaults do. <!-- claim: fields-with-defaults-come-after -->
  A field without one after a field with one is a compile error. <!-- claim: field-without-one-after-field -->
  So is a default that builds its own type, as `next = Node()` in `struct Node`, or builds one whose default builds it back, since each value would need another made first: an optional field with `None` as its default ends it. <!-- claim: default-builds-own-type-as -->
- From outside a type's file, its automatic constructor sets the public fields, and values given by position go to those. <!-- claim: from-outside-type-file-automatic -->
  `_` fields take their defaults. <!-- claim: fields-take-their-defaults -->
  A `_` field with no default is set by a named constructor, a method without `self` that builds one, or by code in its file, which can always build it, as std's `channel()` builds a `Channel`. <!-- claim: field-with-no-default-set -->
- So a kit can add a field with a default to a type it exports, and no other kit's code that builds or matches it breaks. <!-- claim: kit-can-add-field-with -->

## Saving data

<!-- checked as:
from std import json

struct World:
    name = "home"

def main(stdout: Stdout) fails ParseError:
    world = World()
    text = json.dumps(world)
    back = json.loads[World](text)?
    stdout.print(back)
-->
```fennec fragment
from std import json

text = json.dumps(world)
back = json.loads[World](text)?
```

- JSON, TOML and `std.pack` save any type whose fields can all be saved, through one `serialize` and `deserialize`. <!-- claim: json-toml-std-pack-save -->
  A tuple saves as an array of its items. <!-- claim: tuple-saves-as-array-items -->
  Not built yet: a tuple of one item, or one holding a union, which are compile errors. <!-- claim: not-built-yet-tuple-one -->
- TOML has no None, so a field that's `None` is written by leaving its key out, which `toml.loads` reads back as `None`; a `None` in a list, a dict's value or a tuple is a compile error. <!-- claim: toml-no-none-field-none -->
  An enum's case is written as its name, or as a table of its fields under its name, as JSON writes it. <!-- claim: enum-case-written-as-name -->
- An `f32` is saved as the `f32` it is: JSON writes its own shortest text and reads text straight to the nearest `f32`, rounded once, and `std.pack` writes its 4 bytes. <!-- claim: f32-saved-as-f32-json -->
  Each `f32` NaN packs as the one quiet NaN, as a float's does. <!-- claim: each-f32-nan-packs-as -->
  A `float` field loads an `f32` saved before, exactly, and an `f32` field doesn't load a `float`, which it would round. <!-- claim: float-field-loads-f32-saved -->
  TOML reads its numbers as floats, so an `f32` there is its float rounded. <!-- claim: toml-reads-numbers-as-floats -->
  A sized integer saves as the number it is, as said with the sized numbers. <!-- claim: sized-integer-saves-as-number-2 -->
- A generic function writes a `T: Serializable` and reads a `T: Deserializable`, as `def answer[T: Serializable](status: int, value: T) -> str: return json.dumps(value)`. <!-- claim: generic-function-writes-t-serializable -->
  Each call's own type is checked against the format where the call is: `answer(200, value=set[int]())` is refused there, as JSON can't hold a set, and so is a call that hands its own type parameter on to one. <!-- claim: each-call-own-type-checked -->
- A `Table` saves as a list of its items in order, and an `Id` as where its item is in that list. <!-- claim: table-saves-as-list-items -->
  Loading makes a new `Table`, and every `Id` loaded with it finds its item there. <!-- claim: loading-makes-new-table-every -->
  An `Id` has to be in a `Table` saved with it. <!-- claim: id-in-table-saved-with -->
- Saved slot for slot, as `pack.dumps(value, exact=True)` does, a `Table` keeps its slots, so a load hands out the same `Id`s after it. <!-- claim: saved-slot-for-slot-as -->
  An `Id` saves as its slot only where it finds its item. <!-- claim: id-saves-as-slot-only -->
  One whose item has gone saves as missing when it's optional, and otherwise stops the save, since after the load it would find whatever is in its slot. <!-- claim: one-whose-item-gone-saves -->
  A load refuses an `Id` whose generation isn't its slot's, as one saved after its item went by a version that kept them. <!-- claim: load-refuses-id-whose-generation -->
- A union saves tagged with its member's type name, as in `{"Circle": {"radius": 1.0}}`. <!-- claim: union-saves-tagged-with-member -->
  Not built yet: a union with a list, a dict, a set, a tuple, a sized number or a type that takes types in brackets, as `list[int] | str`, which is a compile error. <!-- claim: not-built-yet-union-with -->
- A JSON `null` is a value, and a field left out is missing. <!-- claim: json-null-value-field-left -->
  A default fills only a field left out. <!-- claim: default-fills-only-field-left -->
  So a field that isn't optional fails on `null`, as in "`x` should be an int, but it's null", default or not. <!-- claim: field-isnt-optional-fails-null -->
  An optional field holds `None` for `null` even when its default is something else, so `dumps` then `loads` gives back what was saved. <!-- claim: optional-field-holds-none-for -->
  A field left out takes its default, or `None` if it's optional, and otherwise fails as "`x` is missing". <!-- claim: field-left-out-takes-default -->
  SQL's `NULL` reads the same way. <!-- claim: sql-null-reads-same-way -->
- A `T??`, an optional holding an optional, can't be saved as JSON, since `null` can't tell `None` from an optional holding `None`: that's a compile error, in every format. <!-- claim: t-optional-holding-optional-cant -->
- JSON has no NaN or infinity, so `json.dumps` of a value holding one stops the program, saying where it is, as in "`[1].values[1]` is nan, which JSON can't write". <!-- claim: json-no-nan-infinity-json -->
  It's a bug in the program, as a NaN reaching `int()` is, so `dumps` itself can't fail. <!-- claim: bug-in-program-as-nan -->
- `@skip` and `@serialize(name="uid")` on a field say how it's saved. <!-- claim: skip-serialize-name-uid-field -->
  A generic function's `for f in fields(T):` is checked once, with each field's name and value, as `examples/fields_of_types.fen` shows. <!-- claim: generic-function-for-f-in -->
  Not built yet: annotations a kit defines for fields, and generic code reading them through `fields(T)`. <!-- claim: not-built-yet-annotations-kit -->
  A function takes only `@hot`, so routes are registered in plain code, as in `router.get("/todos/{id}", show_todo)`. <!-- claim: function-takes-only-hot-routes -->
- A `Secret[str]`, from `std.crypto`, can't be saved, printed or logged, and its text comes out only through `expose_secret()`, whose name says so. <!-- claim: secret-str-from-std-crypto -->
  It can be loaded, as what it holds, so a password in a request's body comes in as a `Secret` and never sits in a plain `str`: loading brings a secret in, where saving would let one out. <!-- claim: can-loaded-as-what-holds -->
  Printing one, an f-string or `str()` of one, and saving one in any format are compile errors, and so is doing any of those to something that holds one. <!-- claim: printing-one-f-string-str -->
  Printed through a generic function's `T`, in a failed `assert` or in the failure that ends `main`, it shows `Secret(hidden)`. <!-- claim: printed-through-generic-function-t -->
  `==` on two secrets compares them in constant time, so its timing never says where they differ, and a secret of anything but text or bytes can't be compared. <!-- claim: two-secrets-compares-them-in -->
  `Secret.of(text)` makes one, and `Secret[bytes]` holds a key. <!-- claim: secret-of-text-makes-one -->
  A server's `Certificate`, from `std.net`, holds its private key as one, beside its chain of certificates. <!-- claim: server-certificate-from-std-net -->

Loading is safe on untrusted input: <!-- claim: loading-safe-untrusted-input -->

- A load always makes fresh values, never a link to anything already in the program. <!-- claim: load-always-makes-fresh-values -->
- Nothing the runtime keeps open for this run is saved or loaded: a file, a channel's end, what a pool lends, a database or its transaction, a connection, or a capability. <!-- claim: nothing-runtime-keeps-open-for -->
  Each holds a handle the runtime gave, and the checker carries that to everything holding one, through fields, collections, unions, generics and std's own types, as a pool holds a channel's end, so a load never makes a handle from text. <!-- claim: each-holds-handle-runtime-gave -->
  It's a compile error, as in "JSON can't hold a `File`, kept open by the runtime for this run", saying to save what it's made from, like a path. <!-- claim: compile-error-as-in-json -->
  Std's tests fail when a new std type keeps a private `int` without saying whether it's a handle, so a new handle is never loadable by default. <!-- claim: std-tests-fail-when-new -->
- Every `Id` resolves within its own document, and every `Id` a program makes carries a tag no other has, so an `Id` from one `Table` finds nothing in another of the same type. <!-- claim: every-id-resolves-within-own -->
- `where` rules run again on load, so a value that breaks one fails the load. <!-- claim: where-rules-run-again-load -->
- Unknown fields are refused unless `extra=` says otherwise: `json.loads[Settings](text, extra=.Ignore)`. <!-- claim: unknown-fields-refused-unless-extra -->
  TOML always refuses them. <!-- claim: toml-always-refuses-them -->
  Not built yet: `extra=` for TOML. <!-- claim: not-built-yet-extra-for -->
  `std.pack` loads data from an earlier version of a type by its fields' names: a field the data has and the type doesn't is passed over, a field the type has and the data doesn't takes its default, and one with no default fails the load, naming it. <!-- claim: std-pack-loads-data-from -->
  Cases and union members are found by name too, and an `int` field that's a `float` now reads as one. <!-- claim: cases-union-members-found-name -->
  Each value from `dumps` carries its type's layout, its field and case names. <!-- claim: each-value-from-dumps-carries -->
  A `pack.Packer` writes many values with each layout once, and `pack.Unpacker` reads them back, from a file or fed from a stream. <!-- claim: pack-packer-writes-many-values -->
  `fennec update` locks a kit's layouts in `pack.lock`, and a locked type's single values leave the layout out, as short as before layouts. <!-- claim: fennec-update-locks-kit-layouts -->
  `docs/pack.md` pins the format byte for byte, its header, shape hash and layout, with test vectors. <!-- claim: docs-pack-md-pins-format -->
- JSON and TOML refuse what they'd have to guess at: a number too big for a float, a struct's field given twice, a dict's key given twice, and a dict's int key written any way but its plain digits, or not in quotes. <!-- claim: json-toml-refuse-what-they -->
  A key given twice fails, naming it, as in "the text has `a` twice", never letting the last copy win, since two readers that disagree on which copy wins let a value past a check. <!-- claim: key-given-twice-fails-naming -->
  `std.pack` refuses it too. <!-- claim: std-pack-refuses-too -->
- Untrusted input has depth and size limits, and a reader that meets bad input fails with something its caller can handle: it never stops the program, never takes time or memory past a constant times the input, and never gives a value the input doesn't say. <!-- claim: untrusted-input-depth-size-limits -->
  Each reader is fuzzed against its own rules with inputs malformed, cut short, huge, deeply nested and not UTF-8. <!-- claim: each-reader-fuzzed-against-own -->
  The limits: <!-- claim: limits -->
  - `std.pack`: lists, dicts, structs and cases nest at most 64 deep, one text or `bytes` holds at most 16,000,000 bytes, a load reads at most 16,000,000 items in all, and at most 65,536 that take no bytes, like a struct with nothing saved in it, which would otherwise be made from nothing. <!-- claim: std-pack-lists-dicts-structs -->
    A `pack.Limits` given to `loads` changes them. <!-- claim: pack-limits-given-loads-changes -->
  - JSON and TOML nest at most 500 deep. <!-- claim: json-toml-nest-most-500 -->
    They don't limit the text's size, a string's length or a collection's length: what they make is never more than a few times the text, so the limit on what's read, as a server's on a body, bounds them. <!-- claim: they-dont-limit-text-size -->
  - The HTTP server reads at most 8 blank lines before a request, a request line and headers of at most 16,384 bytes together, each line refused as it's read once it's past what's left of them, at most 100 headers and a body of at most 10,485,760 bytes, by its `content-length` or in chunks. <!-- claim: http-server-reads-most-8 -->
    A chunked body's size lines are at most 1,024 bytes each and, with its trailers, at most 1 MiB in all, each line refused as it's read once it's past what it may hold, and its extensions and trailers are passed over. <!-- claim: chunked-body-size-lines-most -->
    A `transfer-encoding` beside a `content-length`, on an HTTP/1.0 request, or not ending in `chunked`, is a 400, and another coding before `chunked` is a 501, so a proxy in front can't read where a body ends differently. <!-- claim: transfer-encoding-beside-content-length -->
    Past them it answers 414 for the request line, 431 for the headers and 413 for the body, and closes the connection. <!-- claim: past-them-answers-414-for -->
    Each request has to come whole within the server's `timeout` of its first byte, and each answer has to be taken whole within it too, or the connection's closed: a client that sends a byte at a time, or never reads, holds a connection and its answer's memory no longer than that. <!-- claim: each-request-come-whole-within -->
    Between requests, a connection waits up to `timeout` for the next one to start, and that wait isn't taken from the request's own time. <!-- claim: between-requests-connection-waits-up -->
    All the program's servers together hold at most 268,435,456 bytes (256 MiB) of request bodies at once, each counted as its bytes come, 64 KiB at a time, until its connection starts on a next request or closes: a body that would go past that is answered 503 and its connection closed, so many clients each sending a big body at once can't take the program's memory. <!-- claim: all-program-servers-together-hold -->
    Room is taken for what a client has sent, not for what its head says is coming, so clients that only name big lengths can't shut others out. <!-- claim: room-taken-for-what-client -->
    Answers waiting for room to write, as for clients that aren't reading, are held to 268,435,456 bytes (256 MiB) together too: past that, the connection that's waited longest to write is ended, its write failing as `Closed`, so a crowd asking for big answers and never reading them can't take the program's memory either. <!-- claim: answers-waiting-for-room-write -->
    A connection waits on its client when it's waiting for its next request, for its TLS handshake, or for room to write an answer its client isn't reading. <!-- claim: connection-waits-client-when-waiting -->
    A server keeps an eighth of the files the process may open, and at least 16, for what its handlers open: files, databases and connections of their own. <!-- claim: server-keeps-eighth-files-process -->
    The limit is read as the server starts, with the files the process holds then, the workers' polls among them, counted out; the Mac gives a process 25 files while its limit is 50 or under, whatever it says, and that's what's counted. <!-- claim: limit-read-as-server-starts -->
    The program's servers hold at most 16,384 connections at once, or the rest of the files if that's fewer: each connection holds a head being read and its task's memory, so a process allowed a million files would run out of memory long before it ran out of files. <!-- claim: program-servers-hold-most-16 -->
    Once the program's served connections reach that, each new one first ends one held up by its client. <!-- claim: once-program-served-connections-reach -->
    It's the connection that's waited longest on its client, and with none waiting, the request that's sent the fewest bytes, once it's been arriving for 2 seconds: a client sending its head a byte at a time is never waiting, and a crowd of them would otherwise hold every place for their whole timeout, while an upload going at full speed goes last. <!-- claim: connection-waited-longest-client-with -->
    Within each, connections from an address holding more than an eighth of that room go first, so one address's crowd ends its own rather than everyone else's. <!-- claim: within-each-connections-from-address -->
    An IPv6 address counts by its first 64 bits, what one machine is given. <!-- claim: ipv6-address-counts-first-64 -->
    A connection ended so is closed, as if its client had closed it: a read ends, and a write or a handshake fails as `Closed`. <!-- claim: connection-ended-closed-as-if -->
    With none of those, every connection busy, the new one is taken anyway, and a handler's open can then fail with too many open files; past 16,384 it goes to each other worker in turn, the first with one held up by its client ends it and takes the new one in its place, and with none anywhere it's refused, closed at once. <!-- claim: with-none-those-every-connection -->
    A server that runs out of files to take a new connection with ends the longest-waiting one too, and takes the new one. <!-- claim: server-runs-out-files-take -->
    The worker taking connections ends its own longest-waiting one, and when it has none asks the other workers in turn, so it's the longest-waiting on one worker, not of all. <!-- claim: worker-taking-connections-ends-own -->
    For that, the server keeps one file spare, which it lets go of to make the room at once. <!-- claim: for-server-keeps-one-file -->
    On Linux the new connection waits, and takes the spare's file; macOS drops a connection that finds no file at once, so there the spare's file goes to the next. <!-- claim: linux-new-connection-waits-takes -->
    The spare is kept again once a connection has closed. <!-- claim: spare-kept-again-once-connection -->
    Windows has no such limit for sockets, so none is kept there, and its servers' room is the 16,384 alone. <!-- claim: windows-no-such-limit-for -->
    A request's target is a path, `*` for `OPTIONS`, or a whole `http` or `https` URL, whose host then stands for the `host` header; anything else is a 400. <!-- claim: request-target-path-for-options -->
    A header sent twice reaches the handler once, its values joined with `, `, or with `; ` for `cookie`, as HTTP joins a list. <!-- claim: header-sent-twice-reaches-handler -->
    One that HTTP has as a single value is refused with a 400 instead, since two of them could be read two ways: `authorization`, `content-length`, `content-location`, `content-range`, `content-type`, `date`, `from`, `host`, `if-modified-since`, `if-range`, `if-unmodified-since`, `max-forwards`, `origin`, `proxy-authorization`, `range`, `referer`, `transfer-encoding` and `user-agent`. <!-- claim: one-http-single-value-refused -->
    `connection` is read as a list: `close` anywhere in it closes the connection after the answer, and an HTTP/1.0 request's is kept only with `keep-alive`, which the answer then says. <!-- claim: connection-read-as-list-close -->
  - The HTTP client reads at most 102,400 bytes in one line of a response's head, 1,048,576 in the status line and headers together, 1,000 headers, and a body of at most 67,108,864 bytes unless `most_body=` says otherwise, and follows at most 10 redirects. <!-- claim: http-client-reads-most-102 -->
    Past them the request fails. <!-- claim: past-them-request-fails -->
    A redirect from `https` to plain `http` isn't followed: the request fails with `NetError.Tls`, naming both addresses, so what follows, a 307's body too, never leaves in clear. <!-- claim: redirect-from-https-plain-http -->
    A redirect's `location` is read as a URL reference: `//host/path` is another host on the same scheme, held to `net.hosts` as any is, its fragment isn't sent, and a byte past 127 in it is escaped. <!-- claim: redirect-location-read-as-url -->
    A caller's `host` header stands in for the URL's, and its `content-length`, `transfer-encoding` and `connection` are left out, since the client writes how the body's framed and that the connection closes: a request has one of each. <!-- claim: caller-host-header-stands-in -->
    A status is read only from a line that starts `HTTP/1.` and a digit, with three digits from 100 to 599 after it; any other first line fails the request. <!-- claim: status-read-only-from-line -->
  - A connection a server took, from `net.listen`, waits at most 5 minutes for each read given no `timeout=`, then fails with `NetError.TimedOut`, and its `read_line` holds a line to 65,536 bytes, its ending included, unless `max_line=` says otherwise, up to 1,048,576: a client that goes quiet, or sends a line with no end, can't hold a connection or its memory for good. <!-- claim: connection-server-took-from-net -->
    A client's connection, from `net.connect`, waits as long as it takes and holds a line to 1,048,576 bytes. <!-- claim: client-connection-from-net-connect -->
    A line past the most fails with `NetError.Other`, naming the most. <!-- claim: line-past-most-fails-with -->
  - `Time.parse` reads the years from 1678 to 2261 in UTC, the years a `Time` holds, and fails on a moment its offset takes past either end. <!-- claim: time-parse-reads-years-from -->
  - `int.parse`, `float.parse` and the sized ints' `parse` read text of any length, in time in proportion to it. <!-- claim: int-parse-float-parse-sized -->
    A failure quotes text past 40 characters by its first 20 and its length, so a hostile number can't make a message as long as itself. <!-- claim: failure-quotes-text-past-40 -->

## Strings

<!-- checked as:
struct Visitor:
    name: str

def main(stdout: Stdout):
    visitor = Visitor(name="Ana")
    count = 3
    usage = """
        Usage: hoard [options] <path>

          --dry-run    say what would change
        """
    # usage is "Usage: hoard [options] <path>\n\n  --dry-run    say what would change\n"

    greeting = f"""
        Hello, {visitor.name}!
        You have {count} new messages.
        """
    stdout.print(usage, greeting)
-->
```fennec fragment
usage = """
    Usage: hoard [options] <path>

      --dry-run    say what would change
    """
# usage is "Usage: hoard [options] <path>\n\n  --dry-run    say what would change\n"

greeting = f"""
    Hello, {visitor.name}!
    You have {count} new messages.
    """
```

- A string is written in `"` on one line, or in `"""` across lines. <!-- claim: string-written-in-one-line -->
  `f`, `t` and `r` go before either: `f"""` is an f-string, `t"""` a template and `r"""` a raw string, each across lines. <!-- claim: f-t-r-go-before -->
- Between `"""`s, newlines are kept. <!-- claim: between-newlines-kept -->
  A file saved with `\r\n` at its lines' ends, as some editors on Windows do, reads the same as one with `\n`: each is a `\n` in the text. <!-- claim: windows-line-endings-read-same -->
  A newline right after the opening `"""` is dropped, so the text can start on the next line. <!-- claim: newline-right-after-opening-dropped -->
- When the closing `"""` is on a line of its own, the spaces before it are taken off the front of every line, so the text can be indented with the code around it. <!-- claim: when-closing-line-own-spaces -->
  The newline before that closing line is kept, so the text ends with one. <!-- claim: newline-before-closing-line-kept -->
  A line with fewer spaces than the closing `"""` is a compile error, which says how far to indent it. <!-- claim: line-with-fewer-spaces-than -->
  A line of nothing but spaces may have fewer, and is empty. <!-- claim: line-nothing-but-spaces-may -->
  Text right after the opening `"""` isn't counted as indented. <!-- claim: text-right-after-opening-isnt -->
  When the closing `"""` comes after text on its line, nothing is taken off. <!-- claim: when-closing-comes-after-text -->
- Escapes and `{}`s work as in a string on one line: `\n`, `\"` and the rest, and in an f-string each `{}` opens and closes on one line. <!-- claim: escapes-work-as-in-string -->
  Inside a `{}`, a string is written as anywhere else, as in `f"{names["fox"]} is here"`, with no `\` before its quotes. <!-- claim: inside-string-written-as-anywhere -->
  `\"` writes a quote, so three in a row are written `\"\"\"`. <!-- claim: writes-quote-three-in-row -->
  A `\` can't end a line. <!-- claim: cant-end-line -->
- A format after a `:` in a `{}` starts with a width if it has one, to line up columns: `{name:<12}` puts the text on the left of 12 characters, `{score:>6}` on the right and `{title:^20}` in the middle. <!-- claim: format-after-starts-with-width -->
  With no side written, a number goes on the right and anything else on the left. <!-- claim: with-no-side-written-number -->
  A character before the side fills the rest in place of spaces, as `{title:-^20}` does, and a `0` before the width fills with zeros after a number's sign, as `{day:02}` does. <!-- claim: character-before-side-fills-rest -->
  Text already as wide is left whole, and the rest of the format goes after the width: `{price:>8.2f}`. <!-- claim: text-already-as-wide-left -->
- A `"""` that's never closed is a compile error naming the line it opened on, which may be far above where the file ends. <!-- claim: never-closed-compile-error-naming -->
- `fennec fmt` keeps what's between `"""`s byte for byte, each line ending written `\n`, and `fennec lint` and the language server read it as one string. <!-- claim: fennec-fmt-keeps-what-between -->

## Templates

<!-- checked as:
from std import html, process, sqlite
from std.html import HtmlError
from std.process import ProcessError
from std.sql import SqlError

struct Player:
    name: str

struct Visitor:
    name: str

def show(fs: Fs, process: Process, stdout: Stdout) fails SqlError | HtmlError | ProcessError:
    team = "red"
    least = 10
    visitor = Visitor(name="Ana")
    author = "ana"
    with sqlite.open(fs, "game.db")? as db:
        # the literal pieces and the values stay apart
        rows = db.query[Player](t"select name from players where team = {team} and score > {least}")?
        page = html.render(t"<p>Hello, {visitor.name}</p>")?
        result = process.run(t"git log --author={author}")?
        stdout.print(rows, page, result)

def main(fs: Fs, process: Process, stdout: Stdout) fails SqlError | HtmlError | ProcessError:
    show(fs, process, stdout)?
-->
```fennec fragment
# the literal pieces and the values stay apart
rows = db.query[Player](t"select name from players where team = {team} and score > {least}")?
page = html.render(t"<p>Hello, {visitor.name}</p>")?
result = process.run(t"git log --author={author}")?
```

- `std.sqlite` takes them: `db.execute(t"...")` and `db.query[T](t"...")`, with each value bound as a parameter and each row read into a `T` by its columns' names. <!-- claim: std-sqlite-takes-them-db -->
  In a test, each path is a real WAL database file of the test's own, so a test reads as a program does. <!-- claim: in-test-each-path-real -->
- A SQLite `Database` reaches only its own file, as what it was opened through allows. <!-- claim: sqlite-database-reaches-only-own -->
  It takes only what ordinary queries need: reading, inserting, updating and deleting rows, transactions and savepoints, functions, creating, changing and dropping tables, indexes, views and triggers in its own database, and temporary ones of the connection's own. <!-- claim: takes-only-what-ordinary-queries -->
  Anything else fails with `SqlError`, as `ATTACH` of a file, `DETACH`, `VACUUM INTO`, `ANALYZE` and any pragma but the two `std.sqlite` runs itself do. <!-- claim: anything-else-fails-with-sqlerror -->
  SQLite's defensive mode is on, with the schema not trusted. <!-- claim: sqlite-defensive-mode-with-schema -->
  A plain `VACUUM` still works. <!-- claim: plain-vacuum-still-works -->
- `std.postgres` speaks Postgres's protocol in plain Fennec: its messages, signing in with SCRAM-SHA-256, and a query as the extended protocol's messages, its template's values bound apart and its rows read by column type into `sql.rows_as[T]`. <!-- claim: std-postgres-speaks-postgres-protocol -->
  `with postgres.connect(net, entropy, "postgres://app@db.internal/shop", password=secret)? as db:` lends a `PgPool`, a pool of `pool_size=` connections through `std.net`. <!-- claim: with-postgres-connect-net-entropy -->
  `with db.transaction()? as tx:` and `with db.borrow()? as conn:` each lend one connection to a block, with `execute` and `query[T]` as `std.sqlite` has, and wait up to `timeout=`, then fail with `TimedOut`. <!-- claim: with-db-transaction-as-tx-2 -->
  Their defaults are under Pools, and either can be in the URL instead, as `?pool_size=20&timeout=5s`. <!-- claim: their-defaults-under-pools-either -->
  A URL with a password in it has to be a `Secret`, as `env.secret("DATABASE_URL")?` reads one. <!-- claim: url-with-password-in-secret -->
  A plain `str` URL with a password is refused, at compile time when it's written in the source, and otherwise the password goes in `password=`, a `Secret`. <!-- claim: plain-str-url-with-password -->
  A failure shows the URL with its password as `****`. <!-- claim: failure-shows-url-with-password -->
  Its connections are TLS unless `tls=False` says otherwise, and a server that won't take TLS is refused rather than spoken to in the clear. <!-- claim: connections-tls-unless-tls-false -->
  Not built yet: TLS picked by host, in the clear for a loopback host and verified TLS for any other, with the URL's `sslmode=` taking `disable`, `require`, `verify-ca` or `verify-full`, and refusing `prefer` and `allow`; today the URL takes only `pool_size` and `timeout`. <!-- claim: not-built-yet-tls-picked -->
- `t"..."` makes a `std` `Template`, as Python 3.14's t-strings do. <!-- claim: t-makes-std-template-as -->
  It holds the literal pieces and the values separately, and the values' type comes from where it goes, as in `Template[SqlValue]`. <!-- claim: holds-literal-pieces-values-separately -->
  A `Template[T]` has `strings`, one more than its `values`, plus each value's `expressions` as written and its `format_specs`, and `interpolations()` gives each value with both. <!-- claim: template-t-strings-one-more -->
- `html.render(t"...")` gives an `Html`, each value put in for where it is in the page, found from the text around it. <!-- claim: html-render-t-gives-html -->
  Between tags and in a quoted attribute it's escaped. <!-- claim: between-tags-in-quoted-attribute -->
  Where escaping isn't enough, inside a `<script>` or `<style>`, an `on...`, `style` or `srcdoc` attribute, an attribute without quotes, a name or a comment, the page fails with `HtmlError.Misplaced`, naming the value. <!-- claim: where-escaping-isnt-enough-inside -->
  So does a value in a link's attribute, like `href` or `src`, that would make the link anything but `http`, `https`, `mailto` or relative, like `javascript:`: nothing is put in its place silently, and a program that wants a fallback checks the URL first. <!-- claim: value-in-link-attribute-like -->
  An `Html` goes into another as it is, and `html.join` puts pieces one after another, so pages are built from pieces. <!-- claim: html-goes-into-another-as -->
  An `Html` is never loaded from saved data. <!-- claim: html-never-loaded-from-saved -->
- `process.run(t"git log --author={author}")` runs what the template says, its words split at the spaces in the text written in the source. <!-- claim: process-run-t-git-log -->
  A value stays part of one argument whatever it holds, so it can't add an argument or start a command. <!-- claim: value-stays-part-one-argument -->
  A value that starts an argument with `-` fails with `ProcessError.LooksLikeAnOption`, naming the value, since the program would read it as an option, like git's `--upload-pack=`. <!-- claim: value-starts-argument-with-fails -->
  A value later in an argument, like `--depth={depth}`, is fine, and so is one after an argument the template writes as `--`. <!-- claim: value-later-in-argument-like -->
  `process.run("git", ["log"])` takes a program and a list of arguments too. <!-- claim: process-run-git-log-takes -->
- A program `process.run` starts is stopped if it's still running after `timeout=`, 10 minutes unless given, or writes more than `most_output=` bytes, 16 MB unless given, to its standard output or error. <!-- claim: program-process-run-starts-stopped -->
  Each fails with a `ProcessError` case of its own, `TimedOut` or `TooMuchOutput`. <!-- claim: each-fails-with-processerror-case -->
  It's waited on off the task's worker, so a program that hangs holds up nothing else. <!-- claim: waited-off-task-worker-program -->
  On Unix it runs in a process group of its own, and stopping it stops what it started too, as `sh -c` and `make` start programs, and the timeout covers its outputs closing. <!-- claim: unix-runs-in-process-group -->
- `net.listen(port)` binds `127.0.0.1`, so only programs on this machine reach the server, until `host=` says otherwise: `host="0.0.0.0"` opens it to every address the machine has. <!-- claim: net-listen-port-binds-127 -->
  A server in a container, or behind a proxy on another machine, is written `net.listen(8080, host="0.0.0.0")`, as nothing outside reaches it otherwise. <!-- claim: server-in-container-behind-proxy -->
  `net.udp(port=9001)`, a UDP server, binds `127.0.0.1` the same way, while `net.udp()`, on port 0, is a client and binds every address, as any outgoing socket does. <!-- claim: net-udp-port-9001-udp -->
  A UDP socket on `127.0.0.1` that sends elsewhere fails, saying to open it with `host="0.0.0.0"`. <!-- claim: udp-socket-127-0-0 -->
  `host` is an IPv4 address, never a name: `"localhost"` can stand for `127.0.0.1` or `::1`, and systems differ on which comes first. <!-- claim: host-ipv4-address-never-name -->
  A name, `""` or `"*"` fails with `NetError.Other`, saying to leave `host=` out or write `"0.0.0.0"`, and so does an IPv6 address, which isn't built yet, and an address that isn't this machine's. <!-- claim: name-fails-with-neterror-other -->
  `server.host` and a UDP socket's `host` say what's bound, beside `port`. <!-- claim: server-host-udp-socket-host -->
  Not built yet: IPv6, as `"::1"` and `"::"`. <!-- claim: not-built-yet-ipv6-as -->
- `net.get`, `net.post` and `net.request` fail with `NetError.Other` once a response's body passes `most_body=` bytes, the limit under Saving data unless given, however it comes: by its length, in chunks, or until the server hangs up. <!-- claim: net-get-net-post-net -->
  A length past it is refused before any of the body is read. <!-- claim: length-past-refused-before-any -->
- `compress.gunzip`, `unzlib` and `inflate` fail with an `InvalidValue` once what they give back would pass `most=` bytes, 64 MB unless given, so a small file can't fill memory. <!-- claim: compress-gunzip-unzlib-inflate-fail -->
- `process.only("git")` lets a `Process` start only that program, by name. <!-- claim: process-only-git-lets-process -->
  It's a guard against mistakes, not against code that means harm: the program it lets start can still be told to run another, as `git -c alias.x='!sh -c ...' x` does, and it gets this program's whole environment, so a `Process` reaches what `Env` holds. <!-- claim: guard-against-mistakes-not-against -->
- `fs.read_only()` gives an `Fs` that reads and never changes anything: writing, making a folder, removing and creating a file fail with `IoError.PermissionDenied`, `"notes.txt": this Fs only reads, so it can't change it`. <!-- claim: fs-read-only-gives-fs -->
  With `only`, either way round, it reads one folder. <!-- claim: with-only-either-way-round -->
- On Windows an `Fs` narrowed with `only` refuses a path that means more there than its text says, with `IoError.PermissionDenied`: a `:` anywhere but a drive's letter in front, which names a stream of a file, so `config.toml::$DATA` is `config.toml` by another name; a part ending in `.` or a space, which Windows drops; a device's name, like `CON` or `nul.txt`; and a start of `\\?\` or `\\.\`. <!-- claim: windows-fs-narrowed-with-only -->
- `net.client()` gives a `Net` that only connects out, `net.server()` one that only listens, and `net.hosts(["api.example.com", "*.cdn.example.com", "10.0.0.5:5432"])` one that only connects out, to those hosts alone. <!-- claim: net-client-gives-net-only -->
  A host is matched by its name as written in the URL or `connect`, in any case: `*.` covers the names under a domain but not the domain itself, an address matches itself, and `:port` holds it to one port. <!-- claim: host-matched-name-as-written -->
  A request's redirects are held to the list too, and one elsewhere fails rather than being followed. <!-- claim: request-redirects-held-list-too -->
  A UDP socket, which could send anywhere, isn't opened. <!-- claim: udp-socket-which-could-send -->
  What's refused fails with `NetError.Denied`, saying why. <!-- claim: what-refused-fails-with-neterror -->
  Narrowing again, any of these, only takes more away. <!-- claim: narrowing-again-any-these-only -->
  `hosts` holds where a kit may connect by name. <!-- claim: hosts-holds-where-kit-may -->
  It isn't a guard against a listed name that leads to a private address: that's a later `net.public()`. <!-- claim: isnt-guard-against-listed-name -->
- A `str` is never a `Template`, so `db.query`, `html.render` and `process.run` can't be handed text built by joining strings, and SQL, HTML and shell injection can't be written. <!-- claim: str-never-template-db-query -->
  There are no per-library string prefixes. <!-- claim: there-no-per-library-string -->
- `LiteralStr` is a string that came from the source code, as Python's `typing.LiteralString` is. <!-- claim: literalstr-string-came-from-source -->
  Only a string literal, literals joined with `+`, or a choice between literals makes one. <!-- claim: only-string-literal-literals-joined -->
  It goes anywhere a `str` goes, but a `str` is never a `LiteralStr`. <!-- claim: goes-anywhere-str-goes-but -->
  A `Template`'s text pieces are `LiteralStr`, so building one from text read while the program runs is a compile error, and any function may ask for one. <!-- claim: template-text-pieces-literalstr-building -->
  A `list[LiteralStr]` takes only such text at every store: an item set or changed with `+=`, `append`, `insert`, `extend`, a `for ref` over it and a local `ref` into it, and it's never passed by `ref` where a `list[str]` goes. <!-- claim: list-literalstr-takes-only-such -->
  A `Template`'s pieces are fixed once it's made, so changing any of its fields is a compile error: a new one is made with a t-string. <!-- claim: template-pieces-fixed-once-made -->
  It's for strings only. <!-- claim: for-strings-only -->

<!-- checked as:
from std.net import Request

enum SortBy:
    Name
    Score

def order_column(sort_by: SortBy) -> LiteralStr:
    # user input picks between literals, so the result is still a LiteralStr
    match sort_by:
        case .Name: return "name"
        case .Score: return "score"

def order_from(request: Request) -> LiteralStr:
    # text read while the program runs is a str, never a LiteralStr
    return request.query["sort"]
    # error: `order_from` returns a LiteralStr, but this is a str

def main(stdout: Stdout):
    stdout.print(order_column(.Name))
-->
```fennec refused
def order_column(sort_by: SortBy) -> LiteralStr:
    # user input picks between literals, so the result is still a LiteralStr
    match sort_by:
        case .Name: return "name"
        case .Score: return "score"

def order_from(request: Request) -> LiteralStr:
    # text read while the program runs is a str, never a LiteralStr
    return request.query["sort"]
    # error: `order_from` returns a LiteralStr, but this is a str
```

## Calling C

C is called only through the standard library and first-party kits, whose binding to C sits in reviewed runtime code. <!-- claim: c-called-only-through-standard -->
A program sees a safe API, like `with Window.open(...)? as window:`, and can't call C itself: `extern` and `unsafe` are reserved, and never in the language. <!-- claim: program-sees-safe-api-like -->
Not built yet: first-party kits binding C, and a window. <!-- claim: not-built-yet-first-party -->

## Untrusted code

Fennec has no sandbox for untrusted code: don't run code you don't trust, and don't add dependencies you don't understand. <!-- claim: fennec-no-sandbox-for-untrusted -->
Capabilities limit what any dependency can do, with no `unsafe` and no C outside std and first-party kits, but that's no licence to run code nobody has read. <!-- claim: capabilities-limit-what-any-dependency -->
Not built yet: the Den scans, lints and reports each kit's capabilities, and never runs a kit's code. <!-- claim: den-scans-lints-reports-each -->
No program loads and runs code at run time. <!-- claim: no-program-loads-runs-code -->

What each dependency holds is worked out by the compiler, never written. <!-- claim: what-each-dependency-holds-worked -->
It follows every capability the program's code hands to each kit, the kits its dependencies depend on included, and `kit.lock` records what each kit holds beside where it comes from, as `holds http path:../http Net`. <!-- claim: follows-every-capability-program-code -->
A check, run, build or test stops where a kit would now receive a capability `kit.lock` doesn't list for it, saying where it's first handed over, and only `fennec update --accept` accepts it: it lists each change and writes the lock, to be reviewed with the code that made it. <!-- claim: check-run-build-test-stops -->
Plain `fennec update` lists the same and fails. <!-- claim: plain-fennec-update-lists-same -->
No tool accepts one during a build, and no fix does. <!-- claim: no-tool-accepts-one-during -->
A kit's grants belong to its source: a dependency pointed at another path, URL or fork holds nothing until `--accept` accepts them again. <!-- claim: kit-grants-belong-source-dependency -->
Handing a kit less never stops anything: `fennec update` narrows the lock, and `fennec update --check` fails, for CI, when the lock isn't what the code hands over, either way. <!-- claim: handing-kit-less-never-stops -->
`kit.toml` has no `gets`, and refuses one. <!-- claim: kit-toml-no-gets-refuses -->
See the guide's Dependencies. <!-- claim: see-guide-dependencies -->

- A capability is one of the eleven, `Stdout`, `Stderr`, `Stdin`, `Args`, `Env`, `Fs`, `Clock`, `Entropy`, `Process`, `Signals` and `Net`, or one of the open handles: a `File`, a `Server`, a `Connection`, a `UdpSocket` and a `Database`, which reach a file, the network or storage through what they have open. <!-- claim: capability-one-eleven-stdout-stderr -->
  A `Secret` isn't: it carries no authority. <!-- claim: secret-isnt-carries-no-authority -->
- A kit receives what's handed to its functions and methods (the value a method's called on included, and each member's method of a union), what its operators are given, and what goes into the building of its structs, errors and enum cases. <!-- claim: kit-receives-what-handed-functions -->
  It receives what's written into its value after it's built, too: a field set, an item appended or set, and what a place inside it lent with `ref` to other code can hold. <!-- claim: receives-what-written-into-value -->
  What a kit's code gives back and still reaches comes back to it, so it receives whatever that can hold: what its source lends, which it has again once the block ends, and a `shared` value, a channel's end, a pool or what a pool lends, given back by a call, a function it makes or a generator, however deep in what's given back. <!-- claim: what-kit-code-gives-back -->
  A plain value given back is a copy it never sees again. <!-- claim: plain-value-given-back-copy -->
  Through a generic function, a value is what its type is in the copy the program makes: `helper.save[S: Store](fs)` hands `helper` an `Fs`, though `helper` never names `Fs`. <!-- claim: through-generic-function-value-what -->
  A generic type's methods are followed for each type the program has a value of, as printing one calls its `str`. <!-- claim: generic-type-methods-followed-for -->
- A function handed over holds what it reads from around it: nothing for one at the top of a file, what an arrow function or a nested `def` captures, and anything the program holds for one whose making can't be seen, as a parameter or one inside a list. <!-- claim: function-handed-over-holds-what -->
  A kit's function used as a value, the kit's own code handing it out included, gives that kit what its parameters take, and so does an arrow function a kit makes, which is called with that. <!-- claim: kit-function-used-as-value -->
  An iterator handed over is a function too: a generator called right there holds what it was given, and any other may hold anything. <!-- claim: iterator-handed-over-function-too -->
  A failure from one of several holds what each of its errors holds. <!-- claim: failure-from-one-several-holds -->
- What's handed to the program's own code, or to std, isn't counted, and neither is a dependency's code that nothing reaches. <!-- claim: what-handed-program-own-code -->
- Not built yet: narrowing a capability where it's handed over. <!-- claim: not-built-yet-narrowing-capability -->

A program's own `main` is its grant: what `main` takes is everything it may do, and what a dependency holds is worked out and kept in `kit.lock`. <!-- claim: program-own-main-grant-what -->
`fennec fix` never adds to a `main`. <!-- claim: fennec-fix-never-adds-main -->
A kit's program is `src/main.fen`. <!-- claim: kit-program-src-main-fen -->
Not built yet: every other program, for another place it runs, a tool or a task, is a file of its own in `entries/`, run as `fennec run <name>`. <!-- claim: not-built-yet-every-other -->
Not built yet: `kit.lock` records what each program takes, kept up to date by every build: a `main` that takes more builds, and the lock gets what was added, said as it's built, so a widening shows in the source and in the lock. <!-- claim: kit-lock-records-what-each -->
Not built yet: a bare name is a program in `entries/`, anything else a path; a program imports the kit's `src` modules, nothing imports a program, a program's file may hold tests, and a dependency's programs are never built or reached. <!-- claim: bare-name-program-in-entries -->
A program is only a `main`, forever: no `cfg`, no feature flags, no profiles, no shell-string scripts and no install, pre or post hooks. <!-- claim: program-only-main-forever-no -->
Settings are plain values in a `Config` each `main` builds. <!-- claim: settings-plain-values-in-config -->
See the guide's Several programs in one kit. <!-- claim: see-guide-several-programs-in -->

## Capabilities

```fennec
def main(stdout: Stdout, fs: Fs):
    stdout.print("hello")
```

A function reaches outside itself only through what's in its signature, so there's no global `print`. <!-- claim: function-reaches-outside-itself-only -->
The error message has to teach this, since it's the first thing newcomers hit: calling `print`, or reading `stdout` or `fs` in a function that wasn't given it, says how to give it one, or what it's called there. <!-- claim: error-message-teach-since-first -->

What `stdout.print` prints goes out a line at a time to a terminal. <!-- claim: what-stdout-print-prints-goes -->
To a pipe or a file it goes out in batches: the first line at once, then whenever 8 KB has been kept or the program is about to wait, and, once 100 ms has gone since the last write, at the next line the clock is read for. <!-- claim: pipe-file-goes-out-in -->
That's the 1st, 2nd, 4th, 8th and so on since the write: a program printing fast reads the clock a few times in 8 KB rather than at every line, and one printing a line now and then has each go out as it's printed. <!-- claim: 1st-2nd-4th-8th-since -->
So a program killed partway loses only its last moment's lines. <!-- claim: program-killed-partway-loses-only -->
One case is left: lines printed just before a long stretch of work with no prints or waits stay kept until the next one, and a program killed during that stretch loses them. <!-- claim: one-case-left-lines-printed -->
A recording and its replay write only at waits and at 8 KB, as both break the output in the same places whatever the clock says. <!-- claim: recording-replay-write-only-waits -->

A program with tasks hands what it prints to a writer, a thread of its own that writes standard output while the program goes on. <!-- claim: program-with-tasks-hands-what -->
Standard error has one too, and where the two go to the same place, as a terminal or one file, they share one, so they read there in the order they were said. <!-- claim: standard-error-one-too-where -->
A reader that's slow, as a busy disk or a stalled log collector is, holds nothing up: the lines wait for it. <!-- claim: reader-slow-as-busy-disk -->
Once a megabyte is waiting, whatever prints next waits for room, a task parked so its thread goes on with others, and a task that prints nothing never waits on output. <!-- claim: once-megabyte-waiting-whatever-prints -->
Inside a `lock`, a print that finds a megabyte waiting holds its thread, and the lock, until there's room. <!-- claim: inside-lock-print-finds-megabyte -->
Nothing printed is dropped: a program that ends, fails, or is asked to stop writes everything waiting before its last line or its error, so one whose output is never read can't end. <!-- claim: nothing-printed-dropped-program-ends -->
A program with no tasks writes as it prints, with nothing else to hold up. <!-- claim: program-with-no-tasks-writes -->

A capability isn't a value: it's how a program reaches outside itself. <!-- claim: capability-isnt-value-reaches-outside -->
So it's a handle, as "Plain values and handles" says: it, and what holds one, isn't compared, a key or printed, but where a type's own `def ==` or `def str` decides. <!-- claim: so-compared-or-key-compile-errors -->
Asking whether one that might be None is, `out is None`, is fine. <!-- claim: asking-whether-one-might-be -->

## A whole program

A chat server: rooms that every connection shares, a database transaction for each message, and an autosave task. <!-- claim: chat-server-rooms-every-connection -->

```fennec
from std import json, sqlite
from std.log import Log
from std.net import Connection, NetError
from std.sql import SqlError
from std.sqlite import Database

struct Room:
    messages = list[str]()

def join(rooms: shared dict[str, Room], room_name: str, user: str):
    lock rooms as ref current:
        if room_name not in current:
            current[room_name] = Room()
        current[room_name].messages.append(f"{user} joined")

def say(rooms: shared dict[str, Room], room_name: str, user: str, text: str):
    lock rooms as ref current:
        current[room_name].messages.append(f"{user}: {text}")

def recent(rooms: shared dict[str, Room], room_name: str) -> list[str]:
    lock rooms as current:
        return current[room_name].messages[-20:]

def serve(conn: Connection, rooms: shared dict[str, Room], db: Database) fails NetError | SqlError:
    user = conn.read_line()? else return
    room_name = conn.read_line()? else return
    join(rooms, room_name=room_name, user=user)
    for line in conn.lines()?:
        say(rooms, room_name=room_name, user=user, text=line)
        with db.transaction()? as tx:
            _ = tx.execute(
                t"insert into messages (room, author, text) values ({room_name}, {user}, {line})",
            )?
        # the network write waits, so it happens after the lock is released
        for message in recent(rooms, room_name):
            conn.write(f"{message}\n")?

def autosave(rooms: shared dict[str, Room], fs: Fs, clock: Clock) fails IoError:
    while True:
        clock.sleep(30s)
        # your own copy, so the lock ends before the file is written
        snapshot = lock rooms as current:
            current
        fs.write_text("rooms.json", json.dumps(snapshot))?

def main(net: Net, fs: Fs, clock: Clock, stdout: Stdout):
    log = Log(out=stdout)
    shared rooms = dict[str, Room]()
    with sqlite.open(fs, "chat.db")? as db:
        _ = db.execute(t"create table if not exists messages (room text, author text, text text)")?
        with launch(() => autosave(rooms, fs, clock), stop_after=5s)?:
            with net.listen(9000)? as server:
                # each connection gets its own task, and closes when its round ends
                for conn in parallel(server):
                    # one client's failure ends only its own round
                    serve(conn, rooms, db) except why:
                        log.warn(f"dropped a client: {why}")
```

- `rooms` is made in `main` and passed down, so every function that touches it says so. <!-- claim: rooms-made-in-main-passed -->
- Nothing waits inside a lock: `recent` copies the messages out, and the writes to the client happen after. <!-- claim: nothing-waits-inside-lock-recent -->
- A failure in one connection is handled in its round, so it ends only that round. <!-- claim: failure-in-one-connection-handled -->
  Without the `except why:`, it would pass up and end the server. <!-- claim: without-except-why-would-pass -->
  When `main`'s block ends, the autosave task is stopped, the server and every connection close, and so does the database. <!-- claim: when-main-block-ends-autosave -->
- There's no lifetime, move, destructor or `async` anywhere in it. <!-- claim: there-no-lifetime-move-destructor -->

## Building

- `fennec run` runs the tests a change affects, then the program, built through LLVM a function at a time and cached. <!-- claim: fennec-run-runs-tests-change -->
  Where LLVM can't build something yet, it says why, as `fennec build` does, and `fennec test` fails the tests that reach it. <!-- claim: where-llvm-cant-build-something -->
  `fennec` has no interpreter and no JIT. <!-- claim: fennec-no-interpreter-no-jit -->
- A native program is small: `fennec build` links one runtime, and the program's syntax isn't in the image, so a hello-world is about 1.1 MB. <!-- claim: native-program-small-fennec-build -->
- The launcher runs the toolchain a kit asks for, `fennec = "0.0.1"` in `kit.toml`, pinned by its signed manifest's hash in `kit.lock`. <!-- claim: launcher-runs-toolchain-kit-asks -->
  It fetches one only when it's missing, and never with `--offline`, and only `fennec update` moves a pin. <!-- claim: fetches-one-only-when-missing -->
  Not built yet: the release keys, so nothing it fetches verifies today. <!-- claim: not-built-yet-release-keys -->
- A release's archives are the same bytes however often and wherever they're built, so anyone can build one again from its tag and check it against the signed manifest. <!-- claim: release-archives-same-bytes-however -->
  CI builds each platform twice and compares them. <!-- claim: ci-builds-each-platform-twice -->
- `fennec build` makes a native program through LLVM, and `fennec build --release` optimizes the whole program as one. <!-- claim: fennec-build-makes-native-program -->
- `embed_file("path")` gives a file's `bytes`, and `embed_folder("path")` a read-only map from relative path, always with `/`, to `bytes`, in sorted path order. <!-- claim: embed-file-path-gives-file -->
  Both are views into the program's read-only data, with no copy and nothing loaded at startup, and need no capability. <!-- claim: both-views-into-program-read -->
  A missing path, or anything above the folder holding the nearest `kit.toml` (a lone file's own folder when there's none), symlinks included, is a compile error. <!-- claim: missing-path-anything-above-folder -->
  Hidden files are left out, and nothing is compressed. <!-- claim: hidden-files-left-out-nothing -->
  `embed_folder` gives a `std` type with `get(path) -> bytes?`, `len`, and `keys()`, `values()` and `items()` in sorted order. <!-- claim: embed-folder-gives-std-type -->
  Not built yet: holding them in the program's read-only data, which the runtime can't read without `unsafe`. <!-- claim: not-built-yet-holding-them -->
  Today each file's bytes are copied from the program once, the first time any thread reaches them, and every thread reads that copy. <!-- claim: today-each-file-bytes-copied -->
  An `embed_folder`'s two lists are made once on each thread that reaches them. <!-- claim: embed-folder-two-lists-made -->
- A program nests at most 1,000 deep: brackets, calls, blocks, types, patterns, lambdas and prefix operators each count a level, and so does each link of a chain, as `a + b + c` or `x.f().g()`. <!-- claim: program-nests-most-1-000 -->
  Past that, `fennec` refuses the file with ``this nests more than 1000 deep``, in every command, the editor's and the build daemon's, rather than running out of stack, as a file of a few thousand `(` once did. <!-- claim: past-fennec-refuses-file-with -->
  Real code nests a few dozen deep. <!-- claim: real-code-nests-few-dozen -->

## Checks

- Every check stays, unless the compiler proves it can't fail: overflow, bounds, missing keys and divide by zero. <!-- claim: every-check-stays-unless-compiler -->
  A proven check is removed in every function, not only in `@hot` ones. <!-- claim: proven-check-removed-in-every -->
- `x / 0.0` stops the program, as Python's `ZeroDivisionError` does, and so does integer division by zero. <!-- claim: x-0-0-stops-program -->
  The compiler removes the check where it proves the divisor isn't zero. <!-- claim: compiler-removes-check-where-proves -->
- A broken `where` rule stops the program in code, and a load that breaks one fails cleanly. <!-- claim: broken-where-rule-stops-program -->
- `@hot` allows a leftover overflow check, and refuses any leftover bounds, key or integer divide check as a compile error that says why. <!-- claim: hot-allows-leftover-overflow-check -->
  It allows a leftover float divide check too, as it does overflow. <!-- claim: allows-leftover-float-divide-check -->
- Speed never comes from dropping a check: there's no unchecked arithmetic and no switch that turns checks off. <!-- claim: speed-never-comes-from-dropping -->
  There's no `@fast_math` either: a float result is the same bits on every machine and every build, which replays and lockstep games depend on. <!-- claim: there-no-fast-math-either -->

## Speed

- Everyday builds stay fast, and release builds can take as long as they need. <!-- claim: everyday-builds-stay-fast-release -->
- `sum()` over floats, `dot()`, and `std.math`'s vector and matrix reductions add in one fixed pattern, 8 running totals combined pairwise, so they're fast, the same bits on every platform, and more accurate than adding left to right. <!-- claim: sum-over-floats-dot-std -->
  That holds for `sum`, over a list or one item at a time, and for `math.dot(a, b)` over lists. <!-- claim: holds-for-sum-over-list -->
  `std.math`'s sums of four, as in `Vec4.dot` and `Mat4`'s products, keep glam's left-to-right order, which is as fixed, so they match glam bit for bit. <!-- claim: std-math-sums-four-as -->
  Not built yet: `math.fma(a, b, c)`, which rounds `a * b + c` once, the same everywhere. <!-- claim: not-built-yet-math-fma -->
- A float `sum` over `parallel(...)` may round differently from the same sum in a plain loop, and from the same sum written with an `if` or a step that can fail, since each form adds in a pattern of its own. <!-- claim: float-sum-over-parallel-may -->
  Each form gives the same bits on every run and at any thread count: `sum(x for x in parallel(items))` and `sum(x for x in parallel(items) if True)` can differ in their last digits, but neither ever changes. <!-- claim: each-form-gives-same-bits -->
- `@hot` turns a hidden copy into a compile error, and the tracer shows where each copy happens and why. <!-- claim: hot-turns-hidden-copy-into -->
  Anything that may allocate or copy in a `@hot` function, or in what it calls, is an error that says why, and so is any check native code keeps there, like an index it can't place inside its list. <!-- claim: anything-may-allocate-copy-in -->
  A failure is let through, though what it fails with is made as it fails, since the hot path is the one where nothing does. <!-- claim: failure-let-through-though-what -->
  An overflow check the compiler can't prove away stays, as the safety net it is everywhere. <!-- claim: overflow-check-compiler-cant-prove -->

## Still to decide

Nothing right now. <!-- claim: nothing-right-now -->
