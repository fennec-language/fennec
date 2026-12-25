# all.py FOLDER KERNEL...: each kernel's builds timed in turns
import os,subprocess,sys,time
W=sys.argv[1]; V=['r','n','s','l']; import math; prod={v:0 for v in V}; count=0
for k in sys.argv[2:]:
    ps=[f'{W}/{k}.{v}' for v in ['r','n','n','l']]
    if not os.path.exists(ps[0]): ps[0]=ps[1]
    if not all(map(os.path.exists,ps)): print(k,'missing'); continue
    t=[[] for _ in V]; end=time.time()+7; r=0
    while r<8 or (time.time()<end and r<60):
        for i in (range(4) if r%2 else reversed(range(4))):
            a=time.perf_counter(); subprocess.run([ps[i]],env={**os.environ,'FN_SPREAD':'1'} if i==2 else os.environ,stdout=-3,stderr=-3,stdin=-3,cwd='bench/kernels'); t[i].append((time.perf_counter()-a)*1e3)
        r+=1
    b=[min(x) for x in t]; m=[sorted(x)[len(x)//2] for x in t]; count+=1
    for i,v in enumerate(V): prod[v]+=math.log(b[0]/b[i])
    print(f'{k:16} best '+' '.join(f'{x:8.2f}' for x in b)+'  median '+' '.join(f'{x:8.2f}' for x in m)+f'   n {b[0]/b[1]*100:4.0f}%  spread {b[1]/b[2]*100-100:+5.1f}%  nolsr {b[1]/b[3]*100-100:+5.1f}%   (medians {m[1]/m[2]*100-100:+5.1f}% {m[1]/m[3]*100-100:+5.1f}%)',flush=True)
print('mean against Rust',' '.join(f'{v} {math.exp(prod[v]/count)*100:.1f}%' for v in V))
