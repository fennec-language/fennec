# vary.py FOLDER: times in turns, with processor time in the program and in the kernel, and page faults
import os,sys,time
W=sys.argv[1]
def run(p,env):
    a=time.perf_counter(); d=os.open('/dev/null',os.O_RDWR)
    i=os.posix_spawn(p,[p],env,file_actions=[(os.POSIX_SPAWN_DUP2,d,0),(os.POSIX_SPAWN_DUP2,d,1)]); os.close(d)
    _,s,u=os.wait4(i,0); assert s==0,(p,s)
    return (time.perf_counter()-a)*1e3,u.ru_utime*1e3,u.ru_stime*1e3,u.ru_minflt,u.ru_maxrss/1024
def race(n,ps):
    t=[[] for _ in ps]
    for r in range(n):
        for i in (range(len(ps)) if r%2 else reversed(range(len(ps)))): t[i].append(run(f'{W}/{ps[i][0]}',{**os.environ,**ps[i][1]}))
    for (p,e),x in zip(ps,t):
        m=lambda k:sorted(y[k] for y in x)[len(x)//2]
        print(f'{p:16}{" ".join(e.values()):>6}  best {min(y[0] for y in x):7.2f}  median {m(0):7.2f}  user {m(1):6.2f}  kernel {m(2):6.2f}  faults {m(3):5}  MB {m(4):.0f}',flush=True)
sizes=['0','1024','2048','4096','8192']
for _ in range(2):
    race(60,[('id_maps.r',{})]+[('id_maps.n',{'FN_SMALL':s}) for s in sizes])
race(150,[('hello.n',{'FN_SMALL':s}) for s in sizes])
for k in ['struct_keys','dicts','json','binary_trees']:
    race(15,[(k+'.r',{})]+[(k+'.n',{'FN_SMALL':s}) for s in sizes])
for _ in range(2):
    race(25,[('physics.'+x,{}) for x in ['r','n','same','nolsr','oeq','oeqnolsr','align','n2']])
