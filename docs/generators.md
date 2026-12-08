# Generators that can fail

`docs/language.md` gives the rule: a generator that can fail, got with `?` as in `lines = file.lines()?`, stays in the function that got it, which passes its failure up. There it can be named, built on by another generator, and looped over. This page lists what that means case by case. Every case below that isn't allowed is a compile error, and `list(...)` keeps a generator's items to use anywhere.

## Where it can go

- Looped over by a `for`, as `for line in lines:`, or by a builtin that loops, as `sum(lines)`.
- Built on by a generator kept for later, as `doubled = (n * 2 for n in lines)`. That generator fails as the one it goes over does, and passes the failure up where it's looped over. The same holds for one over items that are, or hold, generators that can fail.
- Into `enumerate` or `zip` in a `for` loop's own, named or made right there, as `for at, line in enumerate(lines):` or `for line, other in zip(made()?, others):`. Kept for later, as `numbered = enumerate(lines)`, it isn't allowed.
- Through a `def`'s call, generic or not, as `same(first()?)`, and `except` on that call: what it gives back was made, and counted, where it was called from.

## Where it can't

- Passed to a function as an `Iterator[T]`, given back, or kept in a field.
- Used inside a nested function, an arrow function, a generator kept for later that reads it by name, or a `parallel` body.
- Held in a list, a tuple, a union or a generic struct that's used in any of those, or that `parallel` goes over.
- Given to an arrow function's own parameter, as `sorted(held, key=(gen) => sum(gen))` would be.
- `except` on a generator function's call: making a generator runs none of its body, so the `except` would never run. On an arrow function's call it would leave the failure its `?` counted with nowhere to go.
- A function giving back a generator that can fail, or giving back such a function, given where what's called works out what that function gives back, as `make: () -> T` or a `Maker[T]` holding one, with `?` or `except`. Code there can't tell a `T` is a generator, so it may handle the failure that function's `?` counted, or keep the generator where nothing counts it. A rule giving back a plain value, as `(int) -> bool`, is fine. This is looked at once the function's types are worked out, as are an arrow function's own parameter given one before its type is known and a name read from around that turns out to hold one.

## Names, interfaces and `? from`

- A name keeps one kind of failure, so a name given generators that fail in different ways, or one that can and one that can't, is a compile error.
- An interface's method that gives a generator that can fail is a generator function in each type, failing just as the interface says.
- `? from` wraps a generator's failure only where a `for` loops over it right there, as `for line in file.lines()? from LoadError(...)`.
