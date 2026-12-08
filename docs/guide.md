# Building a program in Fennec

A practical guide to writing a real program today, using a small version of Hoard, a source control tool, as the example. Every sample here compiles and passes its tests on main, and a test checks it: the samples that are files of Hoard are put together as the kit, checked and tested. Anything that doesn't compile yet is marked **planned**, with what to write until it lands. `docs/language.md` is the full language on one page. The standard library's types, functions and methods, each with an example, are on [the API pages](https://fennec-lang.dev/std/), written from std's own source.

## Start a kit

```bash
fennec new hoard
```

That makes a folder:

```text
hoard/
  kit.toml
  AGENTS.md
  .gitignore
  src/
    main.fen
    greeting.fen
```

`kit.toml` names the kit, the Fennec it's built with, and the kits it uses. [kit.toml's keys](#kittoml), below, says what each one means:

```toml
name = "hoard"
version = "0.1.0"
fennec = "0.0.1"

[dependencies]
# A kit this one uses, from git, pinned to the commit `git ls-remote <its address> HEAD` gives:
# physics = { git = "https://example.com/physics", commit = "<the commit's whole hash>" }
```

- `src/main.fen` holds `main`. Every other file under `src` is a module: `src/store.fen` is `store`, and `src/net/sync.fen` is `net.sync`.
- `.gitignore` keeps out the program `fennec build` makes, which is named after the kit. A name with `-`, as `fennec new my-game`, makes the folder `my-game` and the kit `my_game`.
- `src/main.fen` and `src/greeting.fen` are a start to replace. Hoard's own `src/main.fen` comes later in this guide, and nothing in it uses `greeting`, so delete `src/greeting.fen`.
- A file uses another's names only after importing them: `from store import save`, or `import store` and then `store.save(...)`.
- Two files of a kit can't define the same top-level name, so a name means one thing everywhere in the kit.
- Without `export`, a name is private to its kit. Mark what other kits may use: `export def save(...)`.

### Dependencies

`[dependencies]` names the kits this one uses, a line each, by the name its code imports. A kit comes from a folder on this machine, or from git, pinned to one commit by its whole hash:

```toml
[dependencies]
tools = { path = "../tools" }
physics = { git = "https://git.example.com/studio/physics", commit = "3f9c2a1e7b4d3f9c2a1e7b4d3f9c2a1e7b4d3f9c" }
audio = { git = "https://git.example.com/studio/engine", commit = "b5e3d0c47a1f9e2b8c6d4a0f7e3b1c9d5a2f8e60", folder = "kits/audio" }
```

`import physics` reaches the kit's `src/lib.fen`, `import physics.shapes` its `src/shapes.fen`, and `from physics import Body` works as it does for a kit's own files. Another kit reaches only what's marked `export`. A kit imports only what its own `kit.toml` names, so a dependency's dependencies stay its own.

#### A kit from a folder

A kit beside yours is named by its folder, from the folder your `kit.toml` is in:

```text
projects/
  hoard/
    kit.toml         tools = { path = "../tools" }
    src/main.fen     import tools
  tools/
    kit.toml
    src/lib.fen
```

- **Add its line and import it.** There's nothing to fetch, so it needs no `fennec update` until your code first hands it a capability: then `fennec update --accept`, as for a kit from git.
- **It isn't pinned,** as it's work in progress: the next run sees a change to it.
- **It's a kit of its own,** with a `kit.toml` read as yours is, and its own dependencies.
- **A kit from git can't name a path,** where a path means nothing.

#### A kit from git

1. **Find the commit to pin.** `git ls-remote <its address> HEAD` prints the newest commit's whole hash, and `git ls-remote <its address> v1.0` the commit the tag `v1.0` names now. A tag or a branch can move, so a dependency is pinned to a commit, never to either.
2. **Add its line under `[dependencies]`,** with that hash as `commit`, and a `folder` when the kit isn't at the top of its repository. A dependency is one line, however long.
3. **Run `fennec update`.** It fetches the kit and pins it in `kit.lock`.
4. **Import it,** as `import physics` or `from physics import Body`.
5. **The first time your code hands it a capability,** the build stops until `fennec update --accept` lists the capability and records it in `kit.lock`, as [What a dependency holds](#what-a-dependency-holds) says.

To move to a newer commit, change `commit` and run `fennec update` again.

- `fennec update` fetches each kit from git that isn't fetched yet and pins it in `kit.lock` by the hash of its files. It says what each moved pin changes, file by file. Nothing else changes `kit.lock`, and a `kit.toml` that names another commit than `kit.lock` pins is an error until you run it.
- Fetching runs nothing: a kit has no install or build scripts, nothing is checked out, and only `kit.toml` and `src` are taken. From a host that allows it, as GitHub and GitLab do, nothing else is fetched. A fetch is stopped once it has taken more than 256 MiB, or when nothing has come for a minute, and what it left is taken away by the next. A kit whose files come to more than 256 MiB is refused before any of it is read, and so is one with two names that differ only by case, or with a module named outside ASCII, as Fennec's names are. Any other file under `src`, like data `embed_folder` takes, keeps its name as it is, and a kit whose names this machine wouldn't keep as they are, as a Mac takes two spellings of `été` as one, is refused when it's fetched.
- Only `fennec update` and `fennec fetch` reach the network. `fennec fetch` gets each kit `kit.lock` pins that this machine hasn't got, as on a fresh clone. Checking, running, testing and the language server fetch nothing, and say to run `fennec fetch` when a kit is missing. `--offline` refuses to fetch at all.
- A fetched kit is kept in `~/.fennec/kits/`, under the address, commit and folder it was fetched from, so it's found only for a `kit.lock` line naming them. It's checked against its pin each time it's loaded: one whose files changed since, by hand or by a tool, isn't built, and `fennec fetch` gets it again whole.

#### Versions

- **A dependency has no version range.** A kit from git is one commit, and `kit.lock` pins it again by the hash of its files, so every machine builds the same code, and nothing moves until you change `commit` and run `fennec update`.
- **A `tag`, `branch`, `rev` or `version` on a dependency is refused,** each saying how to find the commit it means: `git ls-remote <its address> v1.0` for a tag or a branch, and `git ls-remote --tags <its address>` for the list. To follow a kit's releases, look up the new tag's commit when you move to it.
- **A dependency written as a version alone,** as `physics = "1.0"`, asks for it from the Den, the place for Fennec's kits, which isn't built yet.
- **A kit's own `version` isn't read by anything yet.** It's for the Den.
- **A program has one kit of each name.** A kit is known by the name the `kit.toml` naming it gives it, and the whole program shares those names. When two kits name `http` from two places, or at two commits, `fennec update` stops and says which kit names each. So two kits that use a third at different commits can't be used together yet. Two that name the same kit from the same place share it.

#### What a dependency holds

A dependency holds only what your code hands it, and the compiler works that out: you never write it. `kit.lock` records what each kit holds, one line for each that holds anything:

```
holds http git:https://example.com/http.git folder:http Net
holds saves path:../saves Clock Fs
```

- **A kit handed something new stops the build.** Every check, run, build and test stops where a kit would now receive a capability `kit.lock` doesn't list for it: "`http` would now receive an `Fs` here, which kit.lock doesn't list for it".
- **Only `fennec update --accept` accepts it.** It lists each change, as "`http` now holds `Fs`, first handed over at src/main.fen:12:25", and writes it into `kit.lock`, where it's reviewed with the code that made it. Plain `fennec update` lists the same, as "would now hold", and fails, so a version bump never brings in a new grant unseen. No tool accepts one during a build, and no fix does.
- **What a kit holds belongs to where it comes from.** Each line names the kit's source: its path, or its git URL and the folder in the repository, as a word of its own. Point a dependency somewhere else, another path, URL or fork, and it holds nothing until `fennec update --accept` lists and accepts its grants again, even when the name and the grants are the same.
- **Handing a kit less never stops anything.** `fennec update` narrows the lock, and says so.
- **`fennec update --check` is for CI.** It fails when `kit.lock` isn't what the code hands over, either way. It reaches no network and writes nothing.
- **Every kit counts,** the ones your dependencies depend on too: the compiler sees the whole program.
- **It counts however a capability is held:** passed to a kit's function or operator, held in a struct or a list you hand it, written into a kit's value after it's built, or captured by a function or an iterator you hand it. Through a generic function, a value is what it is in the copy your program makes. A function whose making can't be seen, as one you were handed, may hold anything your program holds: write it where you hand it over, and only what it reads counts.
- **A capability is one of the eleven, `Stdout`, `Stderr`, `Stdin`, `Args`, `Env`, `Fs`, `Clock`, `Entropy`, `Process`, `Signals` and `Net`, or an open handle: a `File`, a `Server`, a `Connection`, a `UdpSocket` or a `Database`.** A `Secret` isn't: it carries no authority.

`kit.toml` has no `gets`: what a kit is handed is worked out, and accepted in `kit.lock`.

Each kit keeps its own names: a program's `Circle` and a dependency's `Circle` are different types, and neither gets in the other's way. A dependency's tests and lints are its own, so `fennec test` and `fennec lint` leave them out, and a change to `kit.lock`, or to a kit from a path, is seen by the next run.

### kit.toml

`kit.toml` is a small part of TOML: keys with values in double quotes, without escapes, `#` comments, and one table, `[dependencies]`. Every error in it points at its line, with a help saying what to write.

Its own three keys come first, before `[dependencies]`, and each is needed:

| Key | What it says |
|---|---|
| `name` | The kit's name: lowercase letters, digits and `_`, starting with a letter. `fennec build` names the program after it. A kit that uses this one imports it by the name its own `kit.toml` gives it, not by this one. `fennec new` and `fennec init` don't take `src`, the folder a kit's code is in. |
| `version` | The kit's own version, as three numbers, like `"0.1.0"`. Nothing reads it yet: it's for the Den. |
| `fennec` | The version of Fennec the kit is built with, as three numbers. The launcher runs that version, fetching it the first time, and `fennec new` writes the one it is. A Fennec older than it refuses the kit: "this kit needs Fennec 0.4.2, and this is Fennec 0.4.0". `"dev"` is a build of Fennec linked with `fennec toolchain link dev <path>`, for working on Fennec itself. |

Any other key, as `description`, `license` or `authors`, is refused: "kit.toml has no key called `description`".

Each line under `[dependencies]` is `name = { ... }`, on one line however long. The name is the one the code imports: lowercase letters, digits and `_`, starting with a letter, and not `std`, `fennec`, `main`, `lib` or `test`. Inside the braces:

| Key | What it says |
|---|---|
| `path` | A kit in a folder on this machine, from the folder this `kit.toml` is in, as `"../tools"`. Not with `git`. |
| `git` | A kit from git: its repository's address, as `https://...`, `ssh://...` or `git@host:path`. `file://...`, a repository on this machine, is for your own kits: a kit fetched from git can't name one. |
| `commit` | Needed with `git`: the commit's whole hash, 40 hex digits as `git rev-parse` gives it, or 64 in a repository that uses SHA-256. |
| `folder` | With `git`, when the kit isn't at the top of its repository: its folder from there, as `"kits/audio"`. |

What's refused, and what it's told:

| Written | Told |
|---|---|
| a `tag`, `branch`, `rev` or `version` in a dependency's braces | that a dependency is pinned to a commit, with the `git` command that finds it |
| a version alone, as `physics = "1.0"` | that it asks for a version from the Den, which isn't built yet |
| `[dependencies.physics]`, as Cargo writes one | to write it on one line under `[dependencies]` |
| a dependency's braces over several lines | to write it on one line |
| `gets = [...]` in a dependency's braces | that the compiler works out what a kit is handed |
| `name` or `version` below `[dependencies]` | that it goes above, since every line below names a dependency |

## `main` and capabilities

A function reaches outside itself only through what's in its signature. So `main` names everything the program may do, and hands each piece to the code that needs it:

```fennec
def main(stdout: Stdout, fs: Fs, args: Args):
    folder = args[0] if len(args) > 0 else "."
    stdout.print(f"saving {folder}")
```

There's no global `print`, and no way to reach the disk or the network without being handed `Fs` or `Net`. The others are `Stderr`, `Stdin`, `Env`, `Clock`, `Entropy`, `Process` and `Signals`. Tests get fakes of each, below.

`stdout.print(...)` can't fail. Standard error is a stream that can be closed under a program, so `stderr.write_line(text)?` can, with an `IoError`. `Args` is what the program was given, without its own name: `len(args)`, `args[0]` and `list(args)` read it. `main` gives back the exit code when it says `-> int`:

```fennec
def main(stdout: Stdout, stderr: Stderr, args: Args) -> int fails IoError:
    if len(args) == 0:
        stderr.write_line("usage: hoard <folder>")?
        return 2
    stdout.print(f"saving {args[0]}")
    return 0
```

When a function deep in a program starts needing one, write it by its usual name, like `fs`, and run `fennec fix`. It gives that function an `fs: Fs` parameter, passes `fs` at each call, and does the same for each caller, up to the first one that already has an `Fs`, or a test. It changes nothing when a function in the chain is a method or is passed around as a value, and leaves the error for you.

`fennec fix` never adds to `main`. What `main` takes is what the program may do, so only a person widens it. When the chain reaches a `main` without an `Fs`, `fennec fix` stops there and says so:

```
error: `load_settings` uses an `Fs`, and `main` doesn't take one
  = help: `fennec fix` doesn't give `main` a capability: add `fs: Fs` to `main` if this program should touch files
```

### Several programs in one kit

A kit's program is `src/main.fen`. Any other program, such as one for each place it runs, a tool, or a task, is a file of its own in `entries/`, beside `src/`, with a `main` of its own:

```
shop/
  kit.toml
  src/
    main.fen
    app.fen
  entries/
    deploy.fen
    seed.fen
```

```fennec planned
# entries/deploy.fen
from app import Config, run

def main(net: Net, env: Env, entropy: Entropy, stdout: Stdout) fails NetError:
    config = Config(port=8080, site=env.get("SITE") else "https://shop.example")
    run(config, net, entropy, stdout)?
    return
```

- **Its `main` is its grant.** What `main` takes is everything that program may do, and there's no second list of it to keep in step. A program run on a laptop and one deployed differ in what their `main`s take.
- **`kit.lock` records what each program takes,** `src/main.fen` included, as `entry entries/deploy.fen takes Net Env Entropy Stdout`, beside what each kit holds. A build keeps it up to date and never stops on it: a `main` that takes more than the lock records builds, and the lock gets what was added, said as it's built; one that takes less builds too, and the lock narrows. A person wrote the wider signature, so the widening shows twice in review: in the source, and in a small file that rarely changes.
- **Tasks are programs too.** `fennec run seed` runs `entries/seed.fen`: a bare name, with no `/` and no `.fen`, is a program in `entries/`, and anything else is a path, as before. There are no shell-string scripts, and no install, pre or post hooks: a task is Fennec, checked like the rest, and takes only what its `main` names.
- **A program imports the kit's modules,** those in `src/`, and nothing imports a program, so code two programs share goes in `src/`, and two `main`s never meet. A program's file can hold tests, and `fennec test` runs them, so its wiring can be tested with fakes.
- **A dependency's programs are its own.** Only its library is what it gives others: a kit never builds, runs or reaches a dependency's `entries/`, so nothing of a dependency runs when it's fetched.
- **A new program only when what it may do differs.** Staging and production differ in values, so they're one program with different settings; a game's client and its server differ in what they may do, so they're two.
- **Settings are plain values.** Each `main` reads what it needs, from `Env`, literals or a file, and builds a `Config` it hands down. Nothing below `main` reads `Env`, and a test builds a `Config` itself.
- **A program is only a `main`.** There's no conditional compilation of any kind: no `cfg`, no feature flags, no profiles, nothing that picks code for a place. What's checked while you edit is what ships.

Not built yet: `entries/`, and `kit.lock`'s record of what each program takes. Until they are, a kit has one program, `src/main.fen`.

`main` ends the program. Failing out of it prints the failure to stderr and exits with code 1, and `def main(...) -> int:` exits with the `int` it gives back. There's no `exit()`.

## Failures and `?`

A function that can fail says so in its signature, and every place it can leave is visible. This is `src/store.fen`, where Hoard keeps file contents under the hash of their bytes:

```fennec src/store.fen
## Where Hoard keeps file contents, each under the hash of its bytes.
from std.crypto import blake3

error StoreError:
    Missing(hash: str)
    Unreadable(path: str)

    ## What went wrong, in words for whoever ran Hoard.
    def message(self) -> str:
        match self:
            case .Missing(hash):
                return f"nothing is saved under {hash}"
            case .Unreadable(path):
                return f"can't read {path}"

## The hash that names `data`: the same bytes always give the same name.
def name_of(data: bytes) -> str:
    return blake3(data)

## Saves `data` in the store under its hash, and gives back the hash.
def save(fs: Fs, data: bytes) -> str fails IoError:
    hash = name_of(data)
    fs.make_dir(".hoard/objects")?
    fs.write_bytes(f".hoard/objects/{hash}", data)?
    return hash

## Reads back what `save` stored under `hash`.
def load(fs: Fs, hash: str) -> bytes fails StoreError:
    path = f".hoard/objects/{hash}"
    there = fs.exists(path) except why:
        fail .Unreadable(path)
    if not there: fail .Missing(hash)
    data = fs.read_bytes(path) except why:
        fail .Unreadable(path)
    return data
```

- `error StoreError:` lists the ways it can fail, each with the data a caller needs.
- `def message(self) -> str` gives a failure its words, for whoever runs the program. Printing a failure, or `{why}` in an f-string, gives them, and so does `why.message()`, and a failure out of `main` leads with them. An error without one prints as it's written, as `StoreError.Missing(hash="ab12")`, which is for you rather than your users. Every error in `std` has words, as `IoError`'s "nothing is at `notes.txt`".
- `?` passes a failure up to the caller. It's only for failures, and a function using it must say `fails`, but for `main`: a failure out of `main` is printed to stderr and exits with code 1, so its `fails` may be left out, as the server's `main` below does.
- `fail .Missing(hash)` leaves with a failure of your own.
- `except why:` handles a failure in a block, and `case` arms right under it handle each case. A `fail` inside it carries the failure it replaces along as a note, which counts as using `why`. There's no `Ok`, `Err` or `Result`: a failure is always handled at the call.
- `else` is only for a missing value: a default, or leaving with `else return`, `else continue` or `else fail ...`.

```fennec fragment
data = load(fs, hash) except why:
    case .Missing(hash):
        stdout.print(f"nothing is saved under {hash}")
        return
    case .Unreadable(path):
        stdout.print(f"couldn't read {path}")
        return
stdout.print(len(data), "bytes")
```

Ignoring a returned value is a compile error. Write `_ = call()` when you mean to throw one away. On a call that can fail, `_ = f()` is a compile error, so handle the failure instead.

## Files

Everything on disk goes through `fs`:

| Call | What it does |
|---|---|
| `fs.read_text(path)?`, `fs.read_bytes(path)?` | Read a whole file |
| `fs.write_text(path, text)?`, `fs.write_bytes(path, data)?` | Write a whole file |
| `fs.exists(path)?` | Whether it's there, failing when it can't look |
| `fs.metadata(path)?` | Its `size`, `is_file` and `is_dir` |
| `fs.list_dir(path)?` | What's in a folder, sorted by name |
| `fs.walk(path)?` | Everything under a folder, at any depth |
| `fs.make_dir(path)?` | Make a folder and any missing parents |
| `fs.remove(path)?` | Remove a file, or an empty folder |

Each failure is an `IoError`.

To write a file a piece at a time, or read one too big for memory, open it with `with`:

```fennec
## Points HEAD at a snapshot's hash.
def set_head(fs: Fs, hash: str) fails IoError:
    # the new HEAD takes the old one's place only when the block ends, synced to the disk
    with fs.create(".hoard/HEAD")? as file:
        file.write_line(hash)?

## Each path listed in an ignore file, one a line.
def ignored(fs: Fs) -> list[str] fails IoError:
    mut found = list[str]()
    with fs.open(".hoardignore")? as file:
        for line in file.lines()?:
            if line != "":
                found.append(line)
    return found

## How many bytes a file holds, read a chunk at a time.
def size_of(fs: Fs, path: str) -> int fails IoError:
    mut total = 0
    with fs.open(path)? as file:
        for chunk in file.chunks(65536)?:
            total += len(chunk)
    return total

## A log line that doesn't matter if the power goes, written without waiting for the disk.
def note(fs: Fs, text: str) fails IoError:
    with fs.create(".hoard/last.log", durable=False)? as file:
        file.write_line(text)?
        # or put what's written so far on the disk now
        file.sync()?
```

- `fs.create` writes into a file of its own beside the path, which takes the path's place only when the block ends, synced to the disk. A block that fails leaves the old file as it was, so there's never half a file.
- `durable=False` skips waiting for the disk, for a file that doesn't matter if the power goes, and `file.sync()?` puts what's written on the disk at any point.
- `fs.open` reads with `lines()` or `chunks(size)`, and `read_text()` or `read_bytes()` for what's left. Writing to a file opened to read, or reading one made to write, fails with an `IoError` when the program runs.
- The `?` on the `with` line covers both opening the file and finishing it at the block's end. There's no `close()`.

## Counting and grouping

`std.collections`' `Counter` counts how many times each thing turns up, and `most_common` gives the most common first:

```fennec
from std.collections import Counter

## The `n` words used most in `text`, each with how many times, the most used first.
def top_words(text: str, n: int) -> list[(str, int)]:
    return Counter.of(text.lower().split()).most_common(n)

test "the words used most come first":
    assert top_words("The cat and the hat", n=1) == [("the", 2)]
```

`words.add(word)` counts one more, and `words[word]` is how many so far, 0 for a word it hasn't seen.

Grouping puts each item under its key, starting the key's list the first time the key turns up:

```fennec
struct Order:
    customer: str
    total: int

## Each customer's orders, under the customer's name.
def by_customer(orders: list[Order]) -> dict[str, list[Order]]:
    mut groups = dict[str, list[Order]]()
    for order in orders:
        if order.customer not in groups:
            groups[order.customer] = list[Order]()
        groups[order.customer].append(order)
    return groups

test "orders are grouped by customer":
    ana = Order(customer="ana", total=3)
    groups = by_customer([ana, Order(customer="ben", total=5), ana])
    assert len(groups["ana"]) == 2 and len(groups["ben"]) == 1
```

- A count kept in a plain dict starts each key at 0, since a key it hasn't got is a failure to read: `counts[key] = (counts.get(key) else 0) + 1`.
- Sorting by count, most first, then by name, sorts pairs with the count made negative: `sorted([(-count, word) for word, count in counts.items()])`.

## Shared state with `shared` and `lock`

Most code passes plain values around: `=` gives you your own copy, and `ref` lets a function change yours. When many tasks have to reach the same value, make it `shared` in `main`, pass it down, and touch it inside `lock`. This is `src/index.fen`:

```fennec src/index.fen
## Which hash each tracked path had when it was last saved, shared by every task.
struct Entry:
    path: str
    hash: str

def record(index: shared dict[str, Entry], path: str, hash: str):
    # one task at a time can change it
    lock index as ref entries:
        entries[path] = Entry(path=path, hash=hash)

def hash_of(index: shared dict[str, Entry], path: str) -> str?:
    # many tasks can read it at once
    lock index as entries:
        found = entries.get(path) else return None
        return found.hash
```

- `lock x as s:` reads, and `lock x as ref s:` changes. Any way out of the block releases it.
- A crash inside `lock x as ref` puts back what the block changed, so nobody sees half a change.
- Don't wait inside a lock, on the network or a channel. Wait first, then lock.
- Two values locked together go in one `lock`: `lock source, target as ref payer, ref payee:`. A `lock` inside another is a compile error, however many calls down it's taken: take them together in one.
- There's no global state. A `shared` value is made in a function, usually `main`, as `shared index = dict[str, Entry]()`.

Each value of a dict changes where it is with `for key, ref value in d.items():`, whether the dict is a `ref` of your own or what a `lock` holds:

```fennec
struct Entry:
    path: str
    hash: str

## Forgets the hash of each entry under `folder`, so the next save hashes it again.
def forget(index: shared dict[str, Entry], folder: str):
    lock index as ref entries:
        for path, ref entry in entries.items():
            if path.startswith(folder):
                entry.hash = ""
```

## `parallel` over data

`parallel(xs)` splits work across cores, with no threads or `async` to manage. This is `src/main.fen`:

```fennec src/main.fen
from index import Entry, hash_of, record
from store import save

## Saves every file under `folder` into the store, hashing them in parallel.
def snapshot(fs: Fs, folder: str, index: shared dict[str, Entry]) -> int fails IoError:
    paths = [path.text for path in fs.walk(folder)? if not fs.metadata(path)?.is_dir]
    # each file is read and hashed in its own task, and the results stay in order
    hashes = [save(fs, fs.read_bytes(path)?)? for path in parallel(paths)]
    for path, hash in zip(paths, hashes):
        record(index, path=path, hash=hash)
    return len(paths)

def main(stdout: Stdout, fs: Fs, args: Args):
    folder = args[0] if len(args) > 0 else "."
    shared index = dict[str, Entry]()
    saved = snapshot(fs, folder, index) except why:
        stdout.print(f"couldn't read {folder}: {why}")
        return
    stdout.print(f"saved {saved} files")
    # a second argument names a file to look up
    if len(args) > 1:
        hash = hash_of(index, args[1]) else "not saved"
        stdout.print(f"{args[1]}: {hash}")
```

- `[f(x) for x in parallel(xs)]` runs in parallel, and gives its results in input order.
- `for ref x in parallel(xs):` changes each item where it is. A body changes only its own item.
- `sum(f(x) for x in parallel(xs))` adds up in a fixed order, so a float total is the same on every run.
- A failure in one round passes up out of the loop once the other rounds stop, as `?` does anywhere.
- A crash in a round is a crash of the code that made the call, as if the round had run there, so in `main` it ends the program.

## Servers

An HTTP server is a function that answers each request, and `server.serve` runs it, with each connection in its own task:

```fennec
from std.net import Request, Response

## Answers `GET /objects/<hash>` with what the store holds under that hash.
def respond(fs: Fs, request: Request) -> Response:
    if request.method != "GET" or not request.path.startswith("/objects/"):
        return Response(status=404, body="nothing here".encode())
    hash = request.path[9:]
    data = fs.read_bytes(f".hoard/objects/{hash}") except why:
        case .NotFound():
            return Response(status=404, body=f"no object {hash}".encode())
        case _:
            return Response(status=500, body=f"couldn't read object {hash}: {why}".encode())
    return Response(status=200, headers={"content-type": "application/octet-stream"}, body=data)

test "a saved object is served"(fs: Fs):
    fs.make_dir(".hoard/objects")?
    fs.write_bytes(".hoard/objects/abc", "hi".encode())?
    answer = respond(fs, Request(method="GET", path="/objects/abc"))
    assert answer.status == 200 and answer.text() == "hi"
    assert respond(fs, Request(method="GET", path="/objects/nope")).status == 404

def main(net: Net, fs: Fs, stdout: Stdout):
    with net.listen(8080)? as server:
        stdout.print(f"serving on http://{server.host}:{server.port}")
        # each connection gets its own task
        server.serve((request) => respond(fs, request))
```

`respond` is a plain function, so its tests call it directly. That's how to test a server: call the function that answers, as this test does, with the requests you want answered.

When the function can fail, the arrow passes the failure on with a `?` of its own, as `server.serve((request) => respond(db, request)?)`. The request it failed on is answered 500, and the server carries on.

A `Request` holds:
- its `method`, as `"POST"`;
- its `path`, without the query;
- its `query`'s parameters, as a `dict[str, str]`;
- its `headers`, by their names in lower case, as a `dict[str, str]` too;
- its `body`, as `bytes`.

`request.text()` reads the body as text, and `request.json[T]()` reads it as JSON into a `T`. Both fail with a `ParseError` saying where, which, like `IoError`, needs no import. A `Response` takes `status`, `headers` and `body`. `json_response(value, status=200)` makes one of a value written as JSON, and `text_response(text, status=200)` one of text, each with its `content-type` set:

```fennec
from std.net import Request, Response, json_response, text_response

struct NewNote:
    text: str

struct Note:
    id: int
    text: str

## Answers `POST /notes` with the note it makes from the JSON it's sent.
def add_note(request: Request, next_id: int) -> Response:
    new = request.json[NewNote]() except why:
        return text_response(f"{why}", status=400)
    return json_response(Note(id=next_id, text=new.text), status=201)

test "a note is made from the JSON it's sent":
    sent = Request(method="POST", path="/notes", body="{\"text\": \"hi\"}".encode())
    answer = add_note(sent, next_id=7)
    assert answer.status == 201 and answer.text() == "{\"id\": 7, \"text\": \"hi\"}"
    assert add_note(Request(method="POST", path="/notes"), next_id=8).status == 400
```

- `json_response` writes its value as `json.dumps` does: a struct as an object of its fields, in the order they're declared, with a space after each `:` and `,`, as `{"id": 7, "text": "hi"}`. `json.dumps(value, indent=2)` puts each on a line of its own.
- `json.loads[T](text)` reads text into a `T`, as `request.json[T]()` does. A key `T` has no field for is refused, saying which, and `extra=.Ignore` lets it be.
- A server's store, such as the notes so far, is a `shared` value made in `main`, which the arrow handed to `serve` passes to the function that answers. That function changes it inside `lock`, as [Shared state](#shared-state-with-shared-and-lock) says.

A server listens on this machine only, `127.0.0.1`, unless `host=` says otherwise, so only programs on this machine reach it. Deploying, below, says how to open it.

For a protocol of your own, loop over the server's connections:

```fennec
from std.net import Connection, NetError

## Sends back each line a client sends, until it hangs up.
def echo(conn: Connection) fails NetError:
    for line in conn.lines(timeout=30s)?:
        conn.write(f"{line}\n")?

def main(net: Net, stdout: Stdout):
    with net.listen(9000)? as server:
        # one task for each connection, which closes when its round ends
        for conn in parallel(server):
            # handle a failure here, or it would pass up and stop the server
            echo(conn) except why:
                stdout.print(f"a connection ended early: {why}")
```

A crash in one connection's task ends only that task, and the server keeps serving. A client quiet for 30 seconds fails its loop with `.TimedOut`. Without `timeout=`, each read on a server's connection waits at most 5 minutes, and a line holds at most 64 KiB unless `read_line`'s `max_line=` says otherwise.

When a block fails, the lines after it don't run, and that's also true of a `with launch` block. So a round's cleanup, written after the block, is skipped exactly when a client hangs up mid-write. There's no `finally`. Put the cleanup in a `with` of your own: the lines after `lend` run when the caller's block ends well, and `lend x except:` runs when it fails:

```fennec
from std.net import Connection, NetError

## A client listed as here while its round runs, and taken off however the round ends.
def present(here: shared set[str], peer: str) -> with str:
    lock here as ref peers:
        peers.add(peer)
    # the caller's block runs here
    lend peer except:
        # the block failed, so the lines below won't run
        lock here as ref peers:
            peers.discard(peer)
    lock here as ref peers:
        peers.discard(peer)

## Sends back each line a client sends, with how many clients are here.
def echo(conn: Connection, here: shared set[str]) fails NetError:
    with present(here, conn.peer) as peer:
        for line in conn.lines(timeout=30s)?:
            mut count = 0
            lock here as peers:
                count = len(peers)
            conn.write(f"{peer}, one of {count}: {line}\n")?

def main(net: Net, stdout: Stdout):
    shared here = set[str]()
    with net.listen(9000)? as server:
        for conn in parallel(server):
            echo(conn, here) except why:
                stdout.print(f"a connection ended early: {why}")
```

### Deploying

In a container, or behind a load balancer on another machine, listen with `host="0.0.0.0"`. A server listens on `127.0.0.1` unless told otherwise, and nothing from outside this machine reaches that, so a server deployed without it is refused at its first health check.

Read the address from the environment, so the same program runs on a laptop and in a container:

```fennec
from std.net import Request, Response, text_response

def respond(request: Request) -> Response:
    return text_response(f"hello from {request.path}")

def main(net: Net, env: Env, stdout: Stdout):
    # HOST=0.0.0.0 in the container, nothing set on a laptop
    host = env.get("HOST") else "127.0.0.1"
    with net.listen(8080, host=host)? as server:
        stdout.print(f"serving on http://{server.host}:{server.port}")
        server.serve(respond)
```

`std` never reads `HOST` itself: where a server listens is written in the program. `host` is an address, never a name, so `HOST=localhost` fails at startup saying what to write instead.

## A task beside you

`with launch(...)` runs a function beside the block until the block ends, so no task outlives the code that started it. A parameter typed `Inbox[T]` gives the task a channel, and the `as` name is its sending end. The `?` on the line covers the task's own failures and `Crashed`:

```fennec
from std.concurrent import Closed, Crashed, Inbox, TimedOut

def total(inbox: Inbox[int], stdout: Stdout):
    stdout.print(sum(number for number in inbox))

def main(stdout: Stdout) fails Crashed | Closed | TimedOut:
    with launch((inbox) => total(inbox, stdout), stop_after=1s)? as numbers:
        for number in range(5):
            numbers.send(number)?
    stdout.print("after")
```

When the block ends, the task's inbox closes, the task sums what it was sent and prints `10`, and only then does `after` print. `stop_after=1s` is how long the block's end waits for the task: past it, every wait the task is in is cut short and the task ends quietly. Without it, the block waits as long as the task runs, so a task that never returns, like a server, holds the block for good. A task that never waits is never stopped, even with `stop_after`, so a loop that only works, or watches `clock.now()`, holds the block too: sleep or receive somewhere in the loop. After another of the block's tasks crashes, it's also how long the block goes on listening for this one. Give it to a task that never returns by itself, and leave it off a worker whose results you want in full. Channels are always bounded, so `send` waits when the task falls behind.

Several tasks go in one `with`, and each takes work from its own inbox. Their answers come back on a channel of your own, made with `channel` from `std.concurrent`:

```fennec
from std.concurrent import Closed, Crashed, Inbox, Sender, channel

def squares(inbox: Inbox[int], answers: Sender[int]) fails Closed:
    for number in inbox:
        answers.send(number * number)?

def main(stdout: Stdout) fails Crashed | Closed:
    numbers = [1, 2, 3, 4, 5, 6]
    with channel[int](size=len(numbers)) as answers:
        with launch(
            (inbox) => squares(inbox, answers.sender())?,
        )? as left, launch(
            (inbox) => squares(inbox, answers.sender())?,
        )? as right:
            for number in numbers:
                if number % 2 == 0:
                    left.send(number)?
                else:
                    right.send(number)?
        mut total = 0
        for _ in numbers:
            total += answers.receive() else 0
        stdout.print(total)
```

- A channel closes when its `with` block ends, or before, with `close()` on the channel or a `Sender`: a send after it fails with `Closed`, and receivers take what's left, then `None`. A task's inbox closes when its `with launch` block ends, so a `for` over it ends there, and that's how the workers above stop. It also closes when the task ends, so a send to a task that has returned fails with `Closed`. A task looping over a channel made outside its block waits until the channel closes, so give each task its own inbox, or `close()` the channel once the last message is sent: every worker reading it stops when it's drained.
- `receive()` gives the next message, or `None` once the channel is closed and empty, as `job = jobs.receive() else break`. `send_within(message, d)` and `receive_within(d)` give up after `d` with `TimedOut`.
- `answers.sender()` and `answers.inbox()` hand one end of a channel to a task, typed `Sender[T]` and `Inbox[T]`.
- A task's inbox holds 16 messages unless `inbox_size=` says otherwise, as `launch(..., inbox_size=256)`.
- The tasks of one `with` end innermost first, and the block's `?` covers each.

## Hashing

`std.crypto` gives `blake3` and `sha256` as lowercase hex, for text or `bytes`, plus `keyed_blake3`, `hmac_sha256`, `derive_key` and `equal`, which compares secrets in constant time. Each hash has a `_digest` form, `blake3_digest`, `sha256_digest`, `keyed_blake3_digest` and `hmac_sha256_digest`, which gives the digest's own bytes rather than hex, for keying another HMAC or building on the hash, as Python's `digest()` beside `hexdigest()`. The same bytes give the same hash on every machine, so a hash names its content, as `name_of` does above. A password or a key goes in a `Secret`, as `Secret.of(text)`: printing it, putting it in an f-string and saving it are compile errors, and `expose_secret()` is the one way to read it, so a search for that name finds every use. `==` on two secrets compares them in constant time, as `equal` does, so checking a password or a token is just `==`. A password to keep goes through `hash_password(password, entropy)`, Argon2id at OWASP's floor of 19 MiB and two passes under a fresh salt, which gives text to store, and `check_password(password, stored)` says whether a password is the one it was made from. A stored hash that isn't one, or whose settings are below that floor or past what's worth checking, 256 MiB, 8 passes or 4 lanes, fails with `PasswordError` rather than being checked: a hash made with settings that high elsewhere is refused. For a name nobody has, check against a made-up hash, so a missing name takes as long to refuse as a wrong password.

`blake3` and `sha256` also take a list or an iterator of text or `bytes`, and hash the chunks in turn, so a large file hashes as it's read, never in memory whole:

```fennec
from std.crypto import blake3

## A file's hash, read 64 KB at a time.
def hash_of(fs: Fs, path: str) -> str fails IoError:
    mut hash = ""
    with fs.open(path)? as file:
        hash = blake3(file.chunks(65536)?)
    return hash
```

## Templates and SQLite

A t-string, `t"..."`, makes a `Template`, as in Python 3.14. It keeps the text you wrote apart from the values, so a value can never become part of a query, a page or a command:

```fennec
type SqlValue = int | str

## The query as a database receives it: the text with a `?` for each value.
def placeholders(query: Template[SqlValue]) -> str:
    mut sent = ""
    for at, text in enumerate(query.strings):
        sent += text
        if at < len(query.values):
            sent += "?"
    return sent

## A column to sort by: the input chooses between texts written here, so it's a `LiteralStr`.
def order_column(by_size: bool) -> LiteralStr:
    return "size" if by_size else "path"

def main(stdout: Stdout):
    # a path someone else chose is a value, never part of the query's text
    path = "a.txt'; drop table entries; --"
    query: Template[SqlValue] = t"select hash from entries where path = {path}"
    stdout.print(placeholders(query))
    stdout.print(query.values)
    stdout.print(order_column(by_size=True))
```

- The values' type comes from where the template goes: here each `{}` has to be a `SqlValue`.
- A `str` is never a `Template`, so an f-string where one is wanted is a compile error.
- `LiteralStr` is text written in the source: a literal, literals joined with `+`, or a choice between literals. It goes anywhere a `str` goes, but text read while the program runs is never one, so input can only choose between texts you wrote.

`std.sqlite` takes these templates, and reads each row into a struct by its columns' names:

```fennec
from std import sqlite
from std.sql import SqlError

struct Entry:
    path: str
    hash: str

def record(fs: Fs, entries: list[Entry]) fails SqlError:
    with sqlite.open(fs, ".hoard/index.db")? as db:
        _ = db.execute(
            t"create table if not exists entries (path text primary key, hash text not null)",
        )?
        # kept when the block ends, and none of it if the block fails
        with db.transaction()? as tx:
            for entry in entries:
                _ = tx.execute(
                    t"insert or replace into entries values ({entry.path}, {entry.hash})",
                )?

def hash_of(fs: Fs, path: str) -> str? fails SqlError:
    mut found = list[Entry]()
    with sqlite.open(fs, ".hoard/index.db")? as db:
        found = db.query[Entry](t"select path, hash from entries where path = {path}")?
    return found[0].hash if len(found) > 0 else None
```

- Each `{}` is bound as a parameter, never pasted into the query's text.
- A column that doesn't fit its field, or a field with no column, fails with `SqlError.Column`, naming it. `query[int]` or `query[str]` reads a single column.
- `execute` gives how many rows it changed. To learn the id a table gave a new row, ask for it with `returning`: `ids = db.query[int](t"insert into notes (title) values ({title}) returning id")?` gives it as `ids[0]`.
- The database is in WAL mode, so reads go on while something writes. Tasks in a `parallel` loop can share one: each transaction gets a connection of its own and the database's one writer, and a task waiting for it pauses without holding a thread.
- In a test, each path is a database of the test's own, fresh for each test, in a temporary folder. It behaves as a file does, so what passes in a test passes for real. `fennec test --real` uses the paths themselves.

## Tests

A test sits beside the code it tests, and names the capabilities it needs, as `main` does. It gets fakes: an in-memory `Fs`, a fixed `Clock`, a `Stdout` and a `Stderr` that keep what's written, for `stdout.captured()` and `stderr.captured()`, and a `Net` that never touches the network and gives only the answers the test sets with `net.script`. Each test starts with nothing. A test can't take `Args` or `Stdin`, so keep `main` thin: it reads its arguments and hands them, as a `list[str]`, to a function the tests call.

```fennec src/store.fen
test "what's saved loads back"(fs: Fs):
    hash = save(fs, "hello".encode())?
    assert load(fs, hash)? == "hello".encode()

test "a hash nothing was saved under is missing"(fs: Fs):
    assert load(fs, "nothing") fails .Missing(hash="nothing")
```

`assert call fails pattern` checks that a call fails with what a `case` pattern matches. When it doesn't, it says what really happened: "it gave ..." or "it failed with ...".

A property test takes its inputs after `for`. Fennec tries many random ones from a fixed seed, so a run repeats exactly, and shrinks a failing input to a small one:

```fennec src/store.fen
test "a hash names its content" for text: str:
    assert name_of(text.encode()) == name_of(text.encode())
```

The fixed `Clock` stands still but for the test's own sleeps, which move it on at once, so a test never waits. A task or `parallel` range the test starts uses the test's fakes: a file it writes is in the test's `Fs`, and what it prints is the test's. It reads the test's `Clock`, but it can't sleep on it, as two tasks sleeping at once would move it by both, in whichever order they ran: it fails, saying so. Sleep in the test itself, or test it with `--real`.

`fennec test --real` gives tests the real disk, clock and network instead. What they print goes out as a run's does, and `stdout.captured()` and `stderr.captured()` still hold it, a task's lines among it.

## Commands

| Command | What it does |
|---|---|
| `fennec run` | Runs the tests a change affects, then the kit's `main`. Arguments after the path go to `main`: `fennec run . src`. |
| `fennec run --no-test` | Runs it without the tests first |
| `fennec test` | Runs the kit's tests, skipping unchanged ones that passed. `--all` runs every one |
| `fennec build` | Makes a native program. `--release` optimizes the whole program as one and leaves out its symbols, `--symbols` with it keeps them for a profiler or a debugger, and `-o hoard` names it |
| `fennec check` | Type-checks without running anything |
| `fennec lint` | What the checker finds, and the linter's rules on top. A kit is done when it passes. `--json` for tools |
| `fennec fix` | Makes the fixes that can't change what the program does |
| `fennec fmt` | Formats the kit in the one style |

`fennec lint` has no settings and no off switch. It refuses everything `fennec check` does first. Beyond the checker, it refuses a name of one or two letters, as too short to say what it is. Three kinds are let through: `i`, `j`, `k`, `n`, `x`, `y`, `z`, `w`, `dt`, `dx`, `dy`, `dz`, `vx`, `vy`, `vz`, `id`, `db`, `tx` and `ch`; two-letter words, like `at` and `to`; and a name that's its type's own in lowercase, like `fs: Fs`. Its hints never fail it. They say where code allocates or copies, for when speed matters: lint only counts them in one line, and `fennec lint --hints` shows each. Its last line says how it went.

`fennec fmt` has no settings either. Every body goes on its own lines, `case` arms included. Only a guard clause that fits stays on the `if`'s line, as `if hp <= 0: return`: an `if` with no `else` whose body is one `return`, `fail`, `break` or `continue`. A bracketed list breaks across lines at 100 characters, while a long string or a long import runs past them. Imports are sorted in two groups, `std` first and then the rest, each alphabetically.

Builds go through LLVM a function at a time and are cached, so an edit rebuilds only what changed. Where LLVM can't build something yet, `fennec run` and `fennec build` say why.

A build is the same bytes every time, wherever it's built:
- **A `--release` build** is the same bytes in any folder, on any machine, at any time, as a release you hand out has to be for anyone to check it by building it again. The files it shows a failure in are named from the kit, as `src/main.fen`, never from the folders you keep it in.
- **A dev build** is the same bytes built again in the same folder, at any time. It shows a failure at the path you gave, whole path and all, which is what you, or an agent reading the failure, want on your own machine.
