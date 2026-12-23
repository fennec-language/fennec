import subprocess, sys, time, os, resource
runs = int(sys.argv[1])
ways = {"rust": None, "8M": {}, "4M": {"FNS": "4096"}, "2M": {"FNS": "2048"}, "1M": {"FNS": "1024"}, "huge": {"FNS": "4"},
        "p512": {"FNP": "512"}, "p2M": {"FNP": "2048"}, "b64": {"FNB": "64"}, "b16": {"FNB": "16"}}
print("| kernel |", " | ".join(ways), "| faults:", " | ".join(ways), "|")
tot = {w: 0 for w in ways}
for name in sys.argv[2:]:
    took = {w: [] for w in ways}; faults = {}
    for r in range(runs):
        for w in (list(ways) if r % 2 else list(ways)[::-1]):
            env = dict(os.environ, **(ways[w] or {})); path = f"/tmp/k/{name}" + (".r" if w == "rust" else "")
            f0 = resource.getrusage(resource.RUSAGE_CHILDREN).ru_minflt
            a = time.perf_counter(); subprocess.run([path], env=env, stdout=subprocess.DEVNULL); took[w].append(time.perf_counter() - a)
            faults[w] = resource.getrusage(resource.RUSAGE_CHILDREN).ru_minflt - f0
    print(f"| {name} |", " | ".join(f"{min(t)*1e3:.2f}/{sorted(t)[runs//2]*1e3:.2f}" for t in took.values()), "|", " | ".join(str(faults[w]) for w in ways), "|", flush=True)
