# Replaced decisions

These were decided and later replaced. They aren't the language: [`language.md`](language.md) is, and [`decisions.md`](decisions.md) says what replaced each one and why. The site doesn't read this file.

## Values and memory

**A copy that would happen on every iteration of a loop is a compile error,** including one in a function the loop calls. The error names the line and why the value is shared: "`state` is copied every iteration because `history` keeps it". The fix is to drop the other holder or restructure.
- A one-time copy inside a loop, where the first write copies and the value has one owner after that, is only a hint, and the compiler may move the copy before the loop.
- `@hot` still forbids any copy at all.

*Why:* In a values language every implicit copy happens at a known line, at most once per sharing. So a loop that copies on every iteration is either a bug or should say `copy` on purpose, and a frame loop can never quietly copy.

## Functions and types

**Replaced on 2026-11-11 by `except`: a failing call is handled at the call, and there's no `Ok`, `Err` or `Result`.** It had three ways:
```fennec
# pass it up
score = load_score(fs, path)?

# use a value instead
score = load_score(fs, path) else 0

# name it, and leave or give a value
score = load_score(fs, path) else as why:
    match why:
        case .Missing(path):
            stdout.print(f"no save at {path}, starting from 0")
            0
        case _:
            fail why
```
- An `else as why:` block leaves, with `return`, `fail`, `break` or `continue`, each checked against the function's signature, or gives a value as its last line.
- Different failures are handled with an ordinary `match why:` inside the block, and `_` is the only catch-all.
- A failure passes on as `fail why`. There's no bare `fail`.
- An `else` block that neither gives a value of the right type nor leaves is a compile error that says which it needs.
- `else as` on a plain optional is a compile error, since there's no failure to name. On `T? fails E`, `?` handles the failure and `else` handles the `None`: `find(n)? else 5`.
- Held in reserve, not built: an `else match:` shortcut, if real code shows that handling one failure and passing the rest up is common. It's 2 of 141 `match`es in the repository today.
- Decided 2026-11-09, after three reviews. This replaces matching on `Ok` and `Err`, `Result` types written in code, `return Err(...)`, and narrowing with `if x is Err(...)`.
*Why:* One failure system instead of two: a failure is never a value that can be stored and forgotten, so nothing silently becomes a placeholder. It's close to Zig's `catch |err| switch`.

**`else as name:` binds the failure in that block,** as Python's `except E as e` does. It leaves, or gives a value, as above. Decided 2026-11-08. Replaced on 2026-11-11: it's written `except name:` now.
```fennec
score = load_score(path) else as failure:
    stdout.print(failure)
    return
```
*Why:* A block that handles a failure usually wants to say which one, and `match` is a lot to write for that.

**`Buffer[T]` is the one public building block for memory.** It's safe, bounds-checked, growable and reference-counted: the same block as a `list`, with public methods. `push` fills the next slot, growing if it's full, `b[i]` reads and writes a filled slot, and `reserve`, `capacity`, `pop`, `truncate` and `is_unique` do the rest, the last being what copy-on-write needs. A buffer tracks how many slots are filled, so reading a slot nothing wrote is an ordinary out-of-bounds failure, and freeing it knows what to release.
*Why:* The built-in collections need no machinery a program can't use, so a game's own pool or ring buffer is built from the same safe piece.

**`is_unique()` is true only when nothing else holds the buffer, and may be false when unsure.** Use it to choose a faster path, like changing a buffer in place rather than copying it, never to change what a program does or prints.
*Why:* How many things hold a value depends on where the compiler keeps temporaries, which can change between versions. A promise that's only ever true when it's safe lets each one answer from what it knows, and keeps output the same.

## Standard library

**JSON and TOML read into plain values.** Objects and tables become dicts in the order written, arrays become lists, and TOML's dates and times stay strings as written. The checker doesn't know the shape of text it hasn't seen, so the values' types are unknown and checked as they're used. Writing takes dicts, lists, tuples and structs. Typed reading, `loads[Settings](text)`, gave a struct, checked as it loads. Replaced: reading is only typed now.

## Supply chain

**A dependency gets only the capabilities its line in `kit.toml` grants, with `gets`.** Replaced on 2026-11-14 by what each kit holds being worked out. `http = { ..., gets = ["Net"] }` reads "http gets Net", and a line without `gets` reads "this kit gets nothing". Locked 2026-11-12, from a package review.
- No `gets` means nothing, and `gets = []` is an error whose fix takes it out, so there's one way to write nothing.
- Entries are capability types as code writes them: `"Fs"`, `"Net"`, `"Clock"`.
- No tool, fix or error help ever writes `gets`. What a dependency gets is a person's decision, and an error about it says so and fixes nothing. `fennec fix` once handed a pinned kit the program's `Fs`, by the fix its own error offered.
- It's checked at every hand-over between kits. The handing kit's line for the receiver has to list every capability the value it hands holds. A kit can hand on only what it holds, so the main kit's lines bound the whole tree, and each `kit.toml` speaks only for its own kit's dependencies.
- `kit.lock` records `holds`: `gets` is what a person wrote, and `holds` is what the compiler saw.
- It goes on the dependency's line, not in a `[grants]` table, so a kit and what it gets are one line in a diff, and removing a kit can't leave a grant behind. TOML's long form, `[dependencies.http]`, takes the same key.
- Narrowing comes later with no redesign: an entry may be a table from the type to how it's narrowed, in the narrowing method's own words, as `{ Fs = { only = "saves/" } }` or `{ Net = { client = true, hosts = ["api.example.com"] } }`. A plain `"Fs"` keeps meaning the whole thing. Since narrowing happens at run time and gives back the same type, the check asks that the value is narrowed where it's handed over, written out, as `saves.load(fs.only("saves/"))`.

*Why:* Capabilities limit what a dependency can do only if something says what each one may hold. Written by a person, beside the line that brings the kit in, it's reviewed where the kit is, and no tool mending a red build can widen it.

## Backend

**Until then, every example that builds natively must give the same output as the interpreter.** An example that's refused goes on a tracked list, which must reach zero. Tests now hold native code to the interpreter's pinned answers, since there's no live interpreter run to compare with.

**While it remained, the JIT aimed for 80% of the speed of the benchmark suite's twins to start, then 85%, and no further.** The JIT is removed now, so this no longer applies. Closing the rest is the release build's job. Optimizations that would slow the JIT's compiling to win the last few percent aren't made.
*Why:* Development builds are for changing code and seeing it run at once. The 110% target applies to release builds.
