<p align="center">
  <img src="site/public/brand/fennec-logo-512.png" alt="Fennec logo" width="160" />
</p>

<h1 align="center">Fennec</h1>

<p align="center"><strong>Fast to write. Fast to build. Fast to run.</strong></p>

<p align="center">
  <a href="https://github.com/fennec-language/fennec/actions/workflows/ci.yml"><img alt="CI" src="https://github.com/fennec-language/fennec/actions/workflows/ci.yml/badge.svg"></a>
  <a href="https://github.com/fennec-language/fennec/actions/workflows/codeql.yml"><img alt="CodeQL" src="https://github.com/fennec-language/fennec/actions/workflows/codeql.yml/badge.svg"></a>
  <a href="https://scorecard.dev/viewer/?uri=github.com/fennec-language/fennec"><img alt="OpenSSF Scorecard" src="https://api.scorecard.dev/projects/github.com/fennec-language/fennec/badge"></a>
</p>

Fennec is a safe, compiled language for games and tools, designed so that the easy way to write something is also the readable way and the fast way, for people and for the AI they work with.

> **Status: early.** `fennec run` type-checks a program and compiles it to machine code through LLVM, and `fennec build` makes a native program you can ship. Nearly all of the language is built, and the syntax will still change.

**Read more:**

- [The language on one page](docs/language.md): every feature, and the source of truth when anything else disagrees
- [Building a program in Fennec](docs/guide.md): a guide to writing a real kit, from `fennec new` to tests
- [fennec-lang.dev](https://fennec-lang.dev/): why Fennec, a tour, and the roadmap

## A taste

```python
from std.collections import Id, Table

struct Enemy:
    name: str
    health = 100 where health >= 0

struct World:
    enemies = Table[Enemy]()

error TargetGone:
    target: Id[Enemy]

## Hits an enemy for 10, or fails if it's gone.
export def attack(ref world: World, target: Id[Enemy]) fails TargetGone:
    enemy = world.enemies.get(target) else fail TargetGone(target)
    world.enemies[target] = copy(enemy, health=max(enemy.health - 10, 0))

def main(stdout: Stdout):
    mut world = World()
    fox = world.enemies.add(Enemy(name="fox"))
    _ = world.enemies.add(Enemy(name="owl", health=5))
    attack(ref world, fox)?

    alive = [enemy for enemy in world.enemies if enemy.health > 0]
    stdout.print(sum(enemy.health for enemy in alive))
```

## Try it

Once a release is out, this installs the launcher, `fennec`, into `~/.fennec/bin`, checked against the release's checksums, and then the newest Fennec through it, which the launcher checks is signed by the release keys. From then on `fennec` runs the version each kit pins, and installs one the first time a kit asks for it. On macOS or Linux:

```bash
curl -fsSL https://fennec-lang.dev/install.sh | sh
```

On Windows, in PowerShell:

```powershell
irm https://fennec-lang.dev/install.ps1 | iex
```

Until then, install it from a checkout of this repository. It needs three things first:

- git, to get the checkout;
- Rust, through [rustup](https://rustup.rs), which installs the version this repository pins by itself;
- a C compiler, for the runtime's C parts: `sudo apt install build-essential` on Debian or Ubuntu, `sudo dnf install gcc` on Fedora, or `xcode-select --install` on macOS.

On Windows, build in the checkout with Rust's gnullvm toolchain and llvm-mingw as [CONTRIBUTING.md](CONTRIBUTING.md) says.

This builds `fennec` for release with every runtime library it links programs with, from the same source, and LLVM's tools, as the toolchain `dev` in `~/.fennec/toolchains`. It installs the launcher as the `fennec` in `~/.fennec/bin`, which runs `dev` outside a kit and in the kits `fennec new` makes. Run it again after pulling:

```bash
git clone https://github.com/fennec-language/fennec && cd fennec
```

```bash
.github/scripts/install.sh
```

Or work in the checkout. Build `fennec` and the runtime library it links programs with together, and again after pulling: `fennec` refuses a runtime library from other source. rustup installs the Rust toolchain this repository pins on first use, with the LLVM tools `fennec` builds programs through:

```bash
cargo build -p fennec -p fennec-runtime
```

`fennec run` and `fennec test` type-check a program first and report every mistake they find, then build it through LLVM a function at a time, cached, so an edit rebuilds only what changed.

```bash
target/debug/fennec run examples/game.fen
```

```bash
target/debug/fennec test examples/testing.fen
```

```bash
target/debug/fennec build --release examples/game.fen -o game
```

A program can span several files as a kit: a folder with a `kit.toml` and its code under `src`. `fennec new my_game` starts one, `fennec init` sets up the current folder and adds Fennec's guidance for coding agents to its `AGENTS.md`, and `fennec run` and `fennec test` with no file run the kit around the current folder.

```bash
target/debug/fennec run examples/projects/arena
```

Every program in [`examples/`](examples) is a test: it must print exactly its `.out` file and pass its own `test` blocks, and every program in [`examples/errors/`](examples/errors) must fail with exactly its `.err` message. The kits in [`examples/projects/`](examples/projects) work the same way.

## Repository layout

- `crates/syntax`: the lexer (with Python-style indentation), parser and syntax tree.
- `crates/check`: the type checker, which also infers every function's signature.
- `crates/ir`: the typed intermediate representation the backends compile.
- `crates/llvm`: the LLVM backend, behind `fennec run` and `fennec build`.
- `crates/rt`: the runtime's code, which `crates/runtime` builds into a library.
- `crates/runtime` and `crates/layout`: the runtime library compiled programs link against, and how values are laid out in memory.
- `crates/build`: content hashes, so a run rebuilds and retests only what changed.
- `crates/kit` and `crates/deps`: loading a kit's files as one program, and reading `kit.toml`, fetching and pinning a kit's dependencies.
- `crates/launcher` and `crates/dist`: the `fennec` people install, which runs the toolchain each kit asks for, and the signed release manifests it checks.
- `crates/loader`: checks a program's compiled objects and links them into memory images.
- `crates/fmt`, `crates/lint` and `crates/lsp`: the formatter, the linter and the language server.
- `crates/daemon`: what a command and the build daemon say to each other, and where the daemon listens, shared by `crates/fennec`, which runs the daemon, and the launcher.
- `crates/fennec`: the `fennec` command.
- `crates/bench` and `crates/count`: the benchmark suite, and counting the instructions a program runs.
- `crates/blake3`, `crates/re`, `crates/parked` and `crates/winfile`: hashing, regular expressions, parked network tasks, and files by their folder's handle on Windows, for the standard library.
- `crates/reference` and `crates/fuzz`: the site's generated reference page, written from the examples, and fuzzing.
- `crates/oracle`: a test oracle that runs a program a second way, so a difference from the compiled program shows a bug. It takes the parser, the checker's types and std's Fennec source from the compiler and models the rest on its own. Fennec itself has no interpreter.
- `crates/temp`: temporary files and folders for tests, removed however a test ends.
- `examples/`: example programs, which double as the test suite.
- `site/`: the website, built with [Astro](https://astro.build) and deployed to Cloudflare on every push to `main`.

### Where to look

- **The language:** [`docs/language.md`](docs/language.md) is the language on one page and the source of truth, and [`docs/decisions.md`](docs/decisions.md) keeps the reasons. The site's reference page, written by `crates/reference`, only gathers the examples under each decision.
- **The standard library** has three homes: its Fennec source and the list of its modules in `crates/syntax/src/stdlib/`, the types of the functions it writes in Rust in `crates/check/src/stdlib/`, and their code in `crates/rt/src/stdlib/`. `env` and `signals` keep their code in `crates/rt/src/` itself. "Adding a standard library module" in [CONTRIBUTING.md](CONTRIBUTING.md) says what goes where.
- **The runtime** is `crates/rt/src/embed/`: the heap, lists, dicts, text, channels, tasks and the HTTP server.
- **Each command** is a function in `crates/fennec/src/`, named in `lib.rs`'s list of commands: `fennec check` and `fennec lint` are in `lint.rs`, `fennec fix` in `fix.rs`, and `fennec run`, `test` and `build` in `run.rs`, `test.rs` and `aot.rs`.
- **"Reference"** names three things: the site's reference page (`crates/reference`); the oracle (`crates/oracle`), a second way to run a program, which tests hold the compiled program to; and the evaluator of the fuzzer's generated programs (`crates/fuzz/src/programs/eval.rs`), which does the same for them.

To work on the site, from the repository root (Node's version is pinned in `.node-version` for fnm; `dev` and `build` also write the reference page from the examples, with cargo):

```bash
npm --prefix site install
```

```bash
npm --prefix site run dev
```

## Contributing

See [CONTRIBUTING.md](CONTRIBUTING.md). Report security problems privately, as described in [SECURITY.md](SECURITY.md).

## License

Licensed under either of [Apache License 2.0](LICENSE-APACHE) or [MIT](LICENSE-MIT), at your option.

The runtime library and the standard library also carry a [runtime library exception](RUNTIME-LIBRARY-EXCEPTION): programs compiled with Fennec don't need to credit Fennec for the parts of it built into them.

Unless you explicitly state otherwise, any contribution intentionally submitted for inclusion in the work by you, as defined in the Apache-2.0 license, shall be dual licensed as above, without any additional terms or conditions.
