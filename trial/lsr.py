# lsr.py FOLDER KERNEL...: each kernel's builds timed in turns
import math,os,subprocess,sys,time
W=sys.argv[1]; V=['r','n','l','c','p','d']; prod={v:0 for v in V}; count=0
print('BEST per kernel in ms, then each against n:  l no strength reduction, c setup counted at any depth, p post-indexed, d dropped if no better')
for k in sys.argv[2:]:
    ps=[f'{W}/{k}.{v}' for v in V]
    if not os.path.exists(ps[0]): ps[0]=ps[1]
    if not all(map(os.path.exists,ps)): print(k,'missing'); continue
    t=[[] for _ in V]; end=time.time()+12; r=0
    while r<10 or (time.time()<end and r<80):
        for i in (range(len(V)) if r%2 else reversed(range(len(V)))):
            a=time.perf_counter(); subprocess.run([ps[i]],stdout=-3,stderr=-3,stdin=-3,cwd='bench/kernels'); t[i].append((time.perf_counter()-a)*1e3)
        r+=1
    b=[min(x) for x in t]; m=[sorted(x)[len(x)//2] for x in t]; count+=1
    for i,v in enumerate(V): prod[v]+=math.log(b[0]/b[i])
    print(f'{k:16}'+' '.join(f'{x:8.2f}' for x in b)+f'   n {b[0]/b[1]*100:4.0f}%  '+' '.join(f'{v} {b[1]/b[i]*100-100:+5.1f}%({m[1]/m[i]*100-100:+5.1f})' for i,v in list(enumerate(V))[2:]),flush=True)
print('mean against Rust',' '.join(f'{v} {math.exp(prod[v]/count)*100:.1f}%' for v in V))
