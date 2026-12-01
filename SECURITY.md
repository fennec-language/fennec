# Security

How to report a vulnerability, what holds in Fennec today, and what doesn't yet.

## Reporting a vulnerability

Please report a security problem privately, through GitHub: open the repository's [Security tab](https://github.com/fennec-language/fennec/security) and choose **Report a vulnerability**. Don't open a public issue. Reports about the compiler, the runtime, the standard library, the `fennec` command, the release archives and the website are all welcome. You'll get a reply within a week.

There's no release yet, so only the latest commit on `main` is supported.

## What holds today

- **Fennec code can't be memory-unsafe.** The language has no `unsafe` and no `extern`, and both words are reserved. The compiler and the runtime are Rust, and every `unsafe` in the repository is counted in [`.github/unsafe-allowed.txt`](https://github.com/fennec-language/fennec/blob/main/.github/unsafe-allowed.txt), with why it's there. CI fails when the count changes, so a new one can't land unless the same pull request lists it, where review sees it.
- **Checks stay on.** Overflow, bounds, missing keys and division by zero are checked unless the compiler proves a check can't fail. There's no unchecked mode, in release builds or anywhere else.
- **Code reaches only what it was handed.** Files, the network, processes, the clock, the environment and randomness come in through capabilities, passed down from `main`. `kit.lock` records what each dependency holds, and a build stops when a change would hand a dependency more, until a person accepts it with `fennec update --accept`.
- **Fetching a kit runs none of its code.** A kit has no install or build scripts, and only its `kit.toml` and `src` are taken. A fetched kit is checked against its pin each time it's loaded.
- **Injection can't be written.** SQLite, Postgres, `std.html` and `process.run` take templates, `t"..."`, which keep each value apart from the text written in the source. A `str` is never a template, so a query, a page or a command can't be built by joining strings. A template's text pieces are fixed when it's made, and a `list[LiteralStr]` takes only text written in the source, wherever it's stored.
- **Secrets stay hidden.** A `Secret` can't be printed, logged or saved, and comparing two is constant-time. `hash_password` uses Argon2id.
- **Servers have limits.** The HTTP server limits a request's head, headers and body, and how long a client has to send a request or take an answer, so a slow or greedy client can't hold the program. [The language](https://github.com/fennec-language/fennec/blob/main/docs/language.md) lists each limit.
- **What slips through is looked for.** Each day, the fuzzers run with new seeds, and every input that found a bug is replayed by every test run once it's fixed. In CI, every example built through LLVM runs under AddressSanitizer, and every program that uses threads runs under ThreadSanitizer, at 4 and 16 threads. CodeQL and OpenSSF Scorecard run weekly, and a pull request that adds a dependency with a known vulnerability is blocked.
- **Builds are reproducible.** CI's release dry run builds each platform twice, from two checkouts on two machines, and checks the archives are the same bytes.

## What doesn't hold yet

- **Signed releases.** [How a release will be signed](https://github.com/fennec-language/fennec/blob/main/docs/releases.md) is designed, and the launcher's checks are tested each night with keys made for the run. The real keys aren't made yet: [#2798](https://github.com/fennec-language/fennec/issues/2798).
- **Connections to private addresses.** `net.hosts` holds where code may connect by name, but a listed name that leads to a private address isn't refused yet.
- **The Den.** Fennec's registry for kits isn't built. Kits come from git, pinned to a commit, or from a path.
