import subprocess, re, sys
exe, n = sys.argv[1], int(sys.argv[2])
modes = ["main", "main-waits", "main-moves", "main-and-idle", "thread-after-one", "thread", "thread-2MB", "thread-here"]
for work in ["sieve", "touch", "alu", "small", "copies"]:
    got = {m: [] for m in modes}
    for turn in range(n):
        for m in modes[turn % 8:] + modes[:turn % 8]:
            got[m].append([int(x) for x in re.findall(r"-?\d+", subprocess.run([exe, m, work], capture_output=True, text=True).stdout)])
    print("##", work, "(best and middle of each pass, then the best first pass's user, system, faults, waits, taken off, from, to)")
    for m, rows in got.items():
        c = list(zip(*rows)); b = min(rows)
        print(f"{m:17} {[min(x) for x in c[:4]]} {[sorted(x)[n//2] for x in c[:4]]} {b[4:]}")
