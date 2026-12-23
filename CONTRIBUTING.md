# Contributing to Fennec

Fennec is early and changes quickly. Ideas, bug reports and pull requests are welcome.

## Building and testing

`.github/scripts/install.sh` installs Fennec from your checkout as a release is installed: the launcher as `~/.fennec/bin/fennec`, and your build, with every runtime library built from the same source, as the toolchain `dev`, which kits made with `fennec new` ask for. Working in the checkout, build the command and its runtime library together, `cargo build -p fennec -p fennec-runtime`: each runtime library is stamped with the build of Fennec it's from, and `fennec` refuses one from other source, saying what to run.

Building needs the Rust version pinned in `rust-toolchain.toml`, which rustup installs on first use with the LLVM tools `fennec` builds programs through, and a C compiler for the runtime's C parts.

```bash
cargo test
```

```bash
cargo build -p fennec -p fennec-runtime
```

```bash
target/debug/fennec run examples/game.fen
```

## Examples are the specification

Every program in `examples/` is a test: it must print exactly its `.out` file and pass its own `test` blocks. Every program in `examples/errors/` must fail with exactly its `.err` message. When you add a feature, add an example that uses it; when you add a guardrail, add an error example that shows its message.

## Adding a standard library module

Each module under `std` has its own files, so modules added in parallel don't touch the same lines:

- `crates/syntax/src/stdlib/`: the names it provides, in `<module>.rs`, and any code written in Fennec, in `<module>.fen`.
- `crates/rt/src/stdlib/`: its functions and methods written in Rust, if it has any.
- `crates/check/src/stdlib/`: their signatures.

Then add the module's name to the `modules!` list in each crate's `stdlib.rs`, one line each.

## Building on Windows

Fennec builds with Rust's `x86_64-pc-windows-gnullvm` toolchain on Windows, as it links programs with LLD and MinGW-w64's libraries rather than Visual Studio. Run `rustup set default-host x86_64-pc-windows-gnullvm` once, and put the `bin` folder of an [llvm-mingw](https://github.com/mstorsjo/llvm-mingw) UCRT release on `PATH`, for `mimalloc`'s C. `.github/scripts/windows.sh toolchain` does both in CI, and `.github/scripts/windows.sh folder target/debug/llvm` gathers the `llvm` folder `fennec` builds programs with: LLVM's tools, LLD and the libraries it links. A build with the MSVC toolchain stops with a compile error that says so.

## Static programs on Linux

On Linux, `fennec build --release` links a program on its own, with musl's C library in it, when there's a `musl` folder beside `fennec`. Without one it links against the system's C library, as other builds do. `.github/scripts/musl-runtime.sh target/debug/musl` makes the folder, with `musl-gcc` from `musl-tools` for the runtime's C parts, and `--debug` after it makes it quickly. CI's `static` job runs the examples built this way in an empty container.

## Changing the lexer, parser or checker

`selfhost/` is Fennec's front end written in Fennec, and a test checks that it matches the Rust one exactly. A change to `crates/syntax` or `crates/check` usually needs the same change in `selfhost/`. "Changing the front end" in [selfhost/README.md](selfhost/README.md) says where.

## The bar a change has to clear

Maintainers land changes as `docs/landing.md` describes. A pull request merges once `CI passed` is green on it: formatting, clippy, the tests and the examples on Linux. Mutation testing and dependency review run on the pull request too, CodeQL and the longest checks run on `main` after it merges, and Windows and macOS are tested every night:

- `cargo fmt --check`, and `cargo clippy` with every warning denied. Safety lints like `unwrap_used`, `panic` and `indexing_slicing` are forbidden outside tests.
- Tests on Linux (x86 and ARM), macOS and Windows.
- Mutation testing on the code the pull request changes: every small change `cargo-mutants` makes must make a test fail.
- `cargo deny` for licenses, advisories and sources, and dependency review for anything new.
- CodeQL on the Rust, the website's code and the workflows.

New dependencies need a reason, and new versions must be at least 7 days old.

## Language design

Design discussion happens in issues. [`docs/language.md`](docs/language.md) is the language as designed, and says what isn't built yet; [`docs/decisions.md`](docs/decisions.md) keeps the reasons behind each decision. A change to the language changes `language.md` in the same pull request. Each sentence there is a claim, on a line of its own ending with its id, and [`docs/claims.txt`](docs/claims.txt) says what shows it: a new sentence takes an id and a row there.
