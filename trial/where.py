# where.py FOLDER KERNEL...: times in turns, then samples every 50 us over many runs, laid over the machine code
import bisect,collections,os,re,subprocess,sys,time
W=sys.argv[1]; ks=sys.argv[2:]
def race(n,ps):
    t=[[] for _ in ps]
    for r in range(n):
        for i in (range(len(ps)) if r%2 else reversed(range(len(ps)))):
            a=time.perf_counter(); subprocess.run([ps[i]],stdout=-3,stderr=-3,stdin=-3); t[i].append((time.perf_counter()-a)*1e3)
    return [(min(x),sorted(x)[len(x)//2]) for x in t]
def prof(elf,runs):
    out=f'{W}/prof.out'
    if os.path.exists(out): os.remove(out)
    e={**os.environ,'LD_PRELOAD':f'{W}/prof.so','PROF_OUT':out}
    if elf.endswith('.r'): e['PROF_MAIN']='1'
    for _ in range(runs): subprocess.run([elf],env=e,stdout=-3,stdin=-3)
    at=collections.Counter(); T=0
    for l in open(out):
        T+=1; at[int(l,16) if not l.startswith('-') else 0]+=1
    d=subprocess.run(['objdump','-d','-C','--no-show-raw-insn',elf],capture_output=True,text=True).stdout.split('\n')
    lines=[]; fn=''; ix={}
    for l in d:
        m=re.match(r'[0-9a-f]+ <(.*)>:$',l)
        if m: fn=m[1]; continue
        m=re.match(r'\s*([0-9a-f]+):\s*(.*)',l)
        if m: ix[int(m[1],16)]=len(lines); lines.append((fn,int(m[1],16),m[2]))
    # The first segment in the maps file may not be the one addresses count from: try each shift.
    seen=[a for a,_ in at.most_common(200)]
    funcs=collections.Counter(); hits=collections.Counter()
    for a,v in at.items():
        if a in ix: hits[ix[a]]+=v; funcs[lines[ix[a]][0]]+=v
        else: funcs['elsewhere (libc, kernel)']+=v
    print(f'== {elf[len(W)+1:]}: {T/runs:.0f} samples a run, 50 us each')
    for f,v in funcs.most_common(12): print(f'FN {v/T*100:5.1f}% {v/runs*50:8.1f} us {f[:90]}')
    # Every stretch of code with samples, with the time at each instruction.
    show=set()
    for i,v in hits.items():
        if v/T>=0.004: show.update(range(max(0,i-6),min(len(lines),i+4)))
    last=None
    for i in sorted(show):
        if last is not None and i!=last+1: print('  ..')
        us=hits[i]/runs*50
        print(f'{us:8.1f} us {lines[i][1]:x} {lines[i][2][:70]}' if hits[i] else f'            {lines[i][1]:x} {lines[i][2][:70]}'); last=i
for k in ks:
    for _ in range(2):
        (a,am),(b,bm)=race(40,[f'{W}/{k}.n',f'{W}/{k}.r']); print(f'TIME {k:10} fennec {a:.2f} (median {am:.2f}) rust {b:.2f} ({bm:.2f}) {b/a*100:.1f}%',flush=True)
for k in ks:
    for x in 'nr': prof(f'{W}/{k}.{x}',60)
