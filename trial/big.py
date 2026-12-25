# big.py FOLDER KERNEL...: each kernel with big blocks spread from several sizes on (in KB; 999999 is never), in turns
import math,os,subprocess,sys,time
W=sys.argv[1]; V=['r','999999','000008','000016','000064','000256']; prod={v:0 for v in V}; count=0
print('BEST per kernel in ms: rust, never, then from 8, 16, 64 and 256 KB')
for k in sys.argv[2:]:
    n=f'{W}/{k}.n'; r=f'{W}/{k}.r'; r=r if os.path.exists(r) else n
    t=[[] for _ in V]; end=time.time()+12; c=0
    while c<10 or (time.time()<end and c<100):
        for i in (range(len(V)) if c%2 else reversed(range(len(V)))):
            a=time.perf_counter(); subprocess.run([r if i==0 else n],env={**os.environ,'FN_BIG':V[max(i,1)]},stdout=-3,stderr=-3,stdin=-3,cwd='bench/kernels'); t[i].append((time.perf_counter()-a)*1e3)
        c+=1
    b=[min(x) for x in t]; m=[sorted(x)[len(x)//2] for x in t]; count+=1
    for i,v in enumerate(V): prod[v]+=math.log(b[0]/b[i])
    print(f'{k:16}'+' '.join(f'{x:8.2f}' for x in b)+f'   n {b[0]/b[1]*100:4.0f}%  '+' '.join(f'{int(v)} {b[1]/b[i]*100-100:+5.1f}%({m[1]/m[i]*100-100:+5.1f})' for i,v in list(enumerate(V))[2:]),flush=True)
print('mean against Rust',' '.join(f'{v} {math.exp(prod[v]/count)*100:.1f}%' for v in V))
