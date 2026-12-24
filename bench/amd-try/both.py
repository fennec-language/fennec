import json, sys
a, b = ({k["name"]: k for k in json.load(open(p))["kernels"]} for p in sys.argv[1:])
t = {n: (a[n].get("time"), b[n].get("time"), 0) for n in a if n in b}
for n, (x, y, _) in sorted(t.items(), key=lambda i: i[1][1] or 0): print(f"BOTH {n:16} {x or 0:6.1f} {y or 0:6.1f}")
for i, what in enumerate(["as they are", "holding 1 GB"]):
    v = [x[i] for x in t.values() if x[i]]
    print("BOTH", what, "average", round(sum(v) / len(v), 1), "at 90 or better", sum(x >= 90 for x in v), "of", len(v))
