import subprocess,sys
ops={10:"Rust's: write, close, rename",11:"+ shared for deleting only",12:"+ renamed while open",13:"+ look, set permissions",14:"+ 3 looks, set permissions (Fennec whole now)",15:"1 look, renamed while open",16:"1 look, closed, renamed",17:"folder handle, renamed by its handle",
20:"Fennec narrowed now",21:"narrowed, no permissions set",22:"narrowed, no permissions, closed first",23:"narrowed, one call each, renamed by handle",
30:"read: Rust's",31:"read: narrowed",32:"read: narrowed, one call",33:"read: narrowed now (looks whether it's a folder)",40:"walk: Rust's",41:"walk: Fennec whole now",42:"walk: narrowed, kinds from the listing",43:"walk: Fennec narrowed now"}
t={o:[] for o in ops}
subprocess.run([sys.argv[1],"10"],capture_output=True)
for _ in range(20):
    for o in ops:
        r=subprocess.run([sys.argv[1],str(o)],capture_output=True,text=True)
        if r.returncode: print(o,r.stderr); sys.exit(1)
        t[o].append(float(r.stdout))
for o in ops: v=sorted(t[o]); print(f"step {ops[o]:55} best {v[0]:7.2f} ms  middle {v[10]:7.2f} ms",flush=True)
