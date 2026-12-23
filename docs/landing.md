# Landing a change

A change merges into `main` once `CI passed` is green on its pull request, and not before. GitHub
runs those checks on Linux, and tests Windows and macOS every night, so a change can be made and
landed from any machine.
A red run on `main` gets a fix or a revert straight away.

```
your branch -> a pull request to main -> CI passed on Linux -> merged -> the longer checks on main -> Windows and macOS that night
```

## What runs when

- **On every pull request:** formatting, the lints and the docs; every test, and every example and
  kit, on Linux (x86-64 and Arm); release builds; an install from a checkout;
  `std.postgres` against a real server; licenses and advisories; the website and the workflows. The
  jobs run side by side.
- **On a pull request that changes the compiler, the runtime or `bench/`:** also the benchmarks and
  the instant-feedback budgets. Wrong output, a program below its floor or an operation over its pin
  fails. A program slower than before the change only warns.
- **On a pull request that touches Windows' or macOS' own code:** also every test on that system.
  `.github/scripts/own-systems.sh` says which, from the change: a function compiled for only one of
  them, a dependency only it has, or its scripts.
- **On `main`, after each merge:** all of that again on Linux, with AddressSanitizer, ThreadSanitizer
  and CodeQL.
- **Every night, on `main`:** every test on Windows, an Arm Mac and an Intel Mac, in the workflow
  "CI Windows and macOS". A job that fails files an issue, "Windows or macOS tests failed on main",
  which is fixed before other work.
- **On a schedule:** coverage and the heap audit every four hours, and fuzzing, Miri, the proofs and
  mutation testing every night.

A pull request that changes only documentation or the website skips what builds or tests Fennec.

A change likely to break Windows or macOS in some other way can be tested there first:
`gh workflow run "CI Windows and macOS" --ref <branch>`.

## The gate on your machine

`.github/scripts/gate.sh` runs most of a pull request's checks on your own machine. Nothing needs it:
it's there to find a failure before pushing. It's written for an Arm Mac, and on Linux some of its
checks don't apply. To run it and open the pull request in one step, with everything committed on your branch, write what the pull request says in a file, and run:

```sh
.github/scripts/open-pr.sh "What it does, in a line" body.md
```

It does the three steps below in order, and stops at the first that fails, with nothing pushed:

1. It merges the latest `main` into your branch, so that the gate tests what will be on `main`. A
   merge that conflicts is undone, so your branch is as it was: merge `main` yourself, resolve it,
   commit, and run it again.
2. It runs the gate, `.github/scripts/gate.sh`. That checks formatting, runs clippy, checks that the workspace and its tests
   compile on Linux with every warning an error, in a Linux container in Fennec's own VM (below), and for Windows, with MinGW-w64's C compiler (`brew install mingw-w64`), runs every test and
   every example and kit. x86-64 is left to CI's native x86-64 jobs. It stops at the first failure and
   prints that step's output. A test program that uses more than a minute of CPU, runs for ten minutes or holds
   more than 4 GB is stopped, and the gate says which. A busy machine can't stop one that isn't stuck. It takes four to five minutes when the build is warm.
3. It pushes your branch, checks that origin has this very commit, and opens the pull request to
   `main`. It merges once CI passes there.

The pull request's text starts with how it was gated: the commit, when, and every step that passed.
To gate a pull request again that's already open, run the same command with `REGATE=1` in front
(`GH=true` does the same). It opens no other pull request. With none open for the branch, it stops
before the gate. Once pushed, it puts the new line first in the text on GitHub, in place of the old
one, and keeps the rest as it is there, edits and all. If the text can't be changed, it fails and
says what to put there by hand.

Say in the text what you measured. Don't join these steps by hand in one command: a failed merge or
gate goes unnoticed that way, and has more than once.

## Branches and worktrees

- **A branch pushed only for a CI run**, such as one to dispatch a workflow from before it's on
  `main`, is deleted as soon as the run finishes: `git push origin --delete <branch>`.
- **Every Monday**, `sweep-branches.yml` deletes the branches on GitHub with no open pull request
  and no commit in seven days. It never touches `main`, `bench-history`, `mac-backup/`, Dependabot's
  branches or the merge queue's. Its summary lists each branch it deleted with its last commit, so
  one taken by mistake can be pushed again. The morning's `nightly-report.sh` warns when there are
  more than 25 branches.
- **On your machine**, `.github/scripts/sweep-worktrees.sh` removes the worktrees under
  `.claude/worktrees` whose branch has landed, that nothing has used for six hours, that nothing is
  running in, and that have nothing uncommitted. It keeps their branches. It never touches a
  `-keep`, `-base` or `-gate` worktree, or a session's own. Run it weekly, or with `--dry-run` to see
  what it would do.
- **On a machine with many worktrees**, run `.github/scripts/sweep-builds.sh --hours 2` every two
  hours. It deletes the `target/` of each worktree that nothing has built in for two hours and nothing
  is running in. It leaves the same worktrees alone as `sweep-worktrees.sh`. A gate that finds
  under 40 GB free runs the same sweep before it builds.

## The Linux VM

The gate's Linux check runs in a Linux VM of Fennec's own: the colima profile `fennec`, whose Docker context is `colima-fennec`. Nothing in Fennec uses Docker's default context, which on a shared Mac can be another project's VM.

- **Make it,** once, with 4 CPUs, 8 GB of memory and 40 GB of disk, without making it Docker's context:

  ```bash
  colima start fennec --cpu 4 --memory 8 --disk 40 --dns 192.168.5.2 --activate=false
  ```

- **Its names** resolve through 192.168.5.2, the gateway of Lima's user-v2 network the VM is on: left to itself, Colima points the VM at 192.168.5.3, which that network doesn't have. For a VM made without `--dns`, set `dns: [192.168.5.2]` in `~/.colima/fennec/colima.yaml`, and `nameserver 192.168.5.2` in the VM's `/etc/resolv.conf` (`colima ssh -p fennec`). The check warns when the VM can't resolve `index.crates.io`.
- **Day to day, nothing to do.** The check starts the VM when it needs it, which the step's time includes, and stops it after 30 minutes with no check. One check runs at a time, whichever worktree's gate starts it.
- **Its disk.** Every worktree shares one target volume and one of fetched crates. Past 75% of the disk, the check removes its `fennec-` volumes and builds them again.
- **Without it,** where there's no profile, it won't start, or its disk is full, the step warns that the Linux check is unavailable and the gate goes on. CI's Linux jobs still check. The gate's summary says the step wasn't run here, and why, and so does the pull request's gated line, which then doesn't say every step passed.
- **Remove it,** with everything in it:

  ```bash
  colima delete fennec
  ```

- **Make it again** with `colima start` as above. The check builds its volumes again the first time, in about 70 s.

## Flakes

A check that fails and then passes on the same code is a flake, and nothing is ever just run again. Each one is written in the flake ledger with:
- the test;
- the commit;
- the machine's load when it failed;
- everything it printed then.

A maintainer reads the ledger each day.

- **On your machine:** a failed gate step is kept under the change it tested: the tree, and the branch with its own commits, the ones not on main. When a later gate of the same change passes, what failed before goes in `flakes.log` in Fennec's folder, `~/.fennec`, beside `work` rather than in it, since what's in `work` is swept after an hour. The same change is the same tree, or the same branch with the same commits of its own, since the gate merges `main` first and main may have moved. A failure on a branch whose own commits changed before it passed was fixed, not shown to be a flake, so it's dropped. A failure that passed after only main moved is a flake only when main's new commits changed nothing it tests. If they changed the failing test's own file, or the compiler and runtime crates every test runs through (`check`, `ir`, `llvm`, `rt`, `runtime` and `syntax`), main may have fixed it, as when a red test on main is fixed there. Then it goes in `fixed-on-main.log` beside the ledger, naming what main changed, and not in the ledger.
- **In CI:** a run that passes only after jobs ran again finds the jobs that failed in its earlier attempts. It keeps their failures as the run's `flakes` artifact.

`.github/scripts/fennec-flakes` lists the ledger by test, most often first. It reads `~/.fennec/flakes.log` or the ledgers it's given, such as a downloaded artifact. `--show TEST` prints a test's entries whole.

## When CI on `main` fails

1. Find the failed job in the Actions tab, under the workflow "CI", "CI Windows and macOS" or
   "CodeQL". Close the issue the Windows and macOS run filed once they pass.
2. If your change caused it, open a fix straight away, or a revert of your change if the fix will
   take a while.
3. If a check fails only now and then, open an issue for it, and fix the check that day.

A run that's going is never cancelled by a newer push. The newest push takes the place of one that's
still waiting, and since each commit holds the ones before it, nothing goes unchecked.

Windows and macOS run in a workflow of their own, so "CI" never waits on them: GitHub has few macOS
runners, and a job can wait hours for one. One that never got a runner runs again by itself, up
to 23 times. `.github/scripts/main-ci.sh` says whether each workflow is green.

## Outside contributions

Pull requests from outside are welcome, and pass the same checks. GitHub may hold the run on a first
contribution until a maintainer approves it.
