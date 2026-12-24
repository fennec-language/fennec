import subprocess,sys,os
n=int(sys.argv[1]); runs={}
progs=[('rust',sys.argv[3],{}),('fennec narrowed',sys.argv[2],{}),('fennec whole',sys.argv[2],{'WHOLE':'1'})]
for r in range(n):
    for name,p,e in progs:
        out=subprocess.run([p],env=dict(os.environ,**e),capture_output=True,text=True).stdout
        for l in out.split('\n'):
            if l.startswith('phase '):
                _,w,v=l.split(); runs.setdefault((name,w),[]).append(float(v))
for name,_,_ in progs:
    print(name,'  '.join(f"{w} {sorted(runs[name,w])[0]:.2f}/{sorted(runs[name,w])[n//2]:.2f}" for w in ('make','walk','open','rest')),flush=True)
