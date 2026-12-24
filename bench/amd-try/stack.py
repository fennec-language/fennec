import subprocess, re, sys, glob, collections
exe, n = sys.argv[1], int(sys.argv[2])
modes = ["main", "main-map", "main-map-touched", "glibc-2", "glibc-16", "glibc-64", "glibc-256", "glibc-512", "glibc-1024", "own", "own-small-pages", "own-odd", "own-2-of-1024"]
def ran():
    out = {}
    for path in glob.glob("/proc/[0-9]*/task/*/schedstat"):
        try:
            with open(path) as f: took = int(f.read().split()[0])
            with open(path[:-9] + "comm") as f: name = f.read().strip()
        except (OSError, IndexError): continue
        out[path] = (name, took)
    return out
def ticks():
    with open("/proc/stat") as f: return [int(x) for x in f.readline().split()[1:]]
got = {m: [] for m in modes}; others = {m: collections.Counter() for m in modes}; whole = {m: [0] * 10 for m in modes}
for turn in range(n):
    for m in modes[turn % 13:] + modes[:turn % 13]:
        before, t0 = ran(), ticks()
        got[m].append([int(x) for x in re.findall(r"\d+", subprocess.run([exe, m], capture_output=True, text=True).stdout)])
        after, t1 = ran(), ticks()
        for path, (name, took) in after.items(): others[m][name] += took - before.get(path, (name, 0))[1]
        whole[m] = [a + y - x for a, x, y in zip(whole[m], t0, t1)]
for m, rows in got.items():
    c = list(zip(*rows))
    print(f"{m:17} {[min(x) for x in c]} {[sorted(x)[n//2] for x in c]}  ticks {whole[m][:8]}  ran {[(k, round(v / n / 1e6, 2)) for k, v in others[m].most_common(5)]}")
