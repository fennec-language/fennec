# time.py N LABEL=PROGRAM...: best and median wall time of each, in turns, with the processor time and waits of its median run
import os,subprocess,sys,time
n=int(sys.argv[1]); P=[a.split('=',1) for a in sys.argv[2:]]; t={l:[] for l,_ in P}; windows=os.name=='nt'
null=os.open(os.devnull,os.O_RDWR)
def run(words,env):
    a=time.perf_counter()
    if windows:
        st=subprocess.run([os.path.abspath(words[0])+'.exe'],env=env,stdout=null,stderr=null).returncode
        return ((time.perf_counter()-a)*1e3,0,0,0,0,0,st)
    pid=os.posix_spawn(words[0],words,env,file_actions=[(os.POSIX_SPAWN_DUP2,null,1)])
    _,st,u=os.wait4(pid,0)
    return ((time.perf_counter()-a)*1e3,u.ru_utime*1e3,u.ru_stime*1e3,u.ru_minflt,u.ru_nvcsw,u.ru_nivcsw,st)
for r in range(n):
    for l,p in (P if r%2 else P[::-1]):
        words=p.split(); env=dict(os.environ)
        while '=' in words[0]: k,v=words.pop(0).split('=',1); env[k]=v
        t[l].append(run(words,env))
for l,v in t.items():
    v.sort(); b,m=v[0],v[len(v)//2]
    print(f'TIME {l:26s} best {b[0]:7.1f} median {m[0]:7.1f} | user {m[1]:6.1f} sys {m[2]:6.1f} faults {m[3]:6d} waits {m[4]:6d} switched {m[5]:6d} status {m[6]}',flush=True)
