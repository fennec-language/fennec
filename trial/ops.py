import subprocess,sys
ops={10:"Rust's",20:"Fennec narrowed now",50:"open root and folder",51:"+ look",52:"+ create, write, remove",53:"+ create, write, let go of folders, rename by path",54:"folder in one call, cap rename",55:"cap opens, rename by handle",56:"cap opens, folder's path once, std rename",57:"folder in one call, path once, std rename",58:"cap opens, rename by the short path",59:"let go of folders, whole path, std rename",23:"one call each, renamed by handle"}
t={o:[] for o in ops}
subprocess.run([sys.argv[1],"10"],capture_output=True)
for _ in range(20):
    for o in ops:
        r=subprocess.run([sys.argv[1],str(o)],capture_output=True,text=True)
        if r.returncode: print(o,r.stderr); sys.exit(1)
        t[o].append(float(r.stdout))
for o in ops: v=sorted(t[o]); print(f"step {ops[o]:55} best {v[0]:7.2f} ms  middle {v[10]:7.2f} ms",flush=True)
