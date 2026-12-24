import ctypes, os, subprocess, sys, time, resource
folder = sys.argv[1]
libc = ctypes.CDLL(None)
def small(): libc.prctl(41, 1, 0, 0, 0)
def once(path, before):
    a = time.perf_counter()
    p = subprocess.Popen([path], stdout=-3, preexec_fn=before)
    _, _, use = os.wait4(p.pid, 0)
    return (time.perf_counter() - a) * 1e3, use.ru_utime * 1e3, use.ru_stime * 1e3, use.ru_minflt, use.ru_maxrss // 1024
def table(title, before):
    print("##", title)
    for name in ["sieve", "sieve8", "make", "graph"]:
        paths = [f"{folder}/{name}.{kind}" for kind in ("n", "r")]
        runs = {p: [] for p in paths}
        for turn in range(12):
            for p in paths[turn % 2:] + paths[:turn % 2]: runs[p].append(once(p, before))
        for p in paths:
            best = min(runs[p])
            print(f"{os.path.basename(p):10} wall {best[0]:7.2f}  user {best[1]:7.2f}  system {best[2]:6.2f}  faults {best[3]:6}  {best[4]} MB")
subprocess.run("lscpu | grep -E 'Model name|L1d|L2|L3|Hyperv'; cat /sys/kernel/mm/transparent_hugepage/enabled /sys/kernel/mm/transparent_hugepage/defrag; uname -r", shell=True)
table("as the machine is", None)
table("no huge pages at all", small)
subprocess.run("echo always | sudo tee /sys/kernel/mm/transparent_hugepage/enabled", shell=True)
table("huge pages for everything", None)
