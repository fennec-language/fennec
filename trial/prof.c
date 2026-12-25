#define _GNU_SOURCE
#include <signal.h>
#include <time.h>
#include <stdio.h>
#include <stdlib.h>
#include <ucontext.h>
#include <unistd.h>
#include <string.h>
#include <sys/syscall.h>
#include <pthread.h>
#include <dlfcn.h>
#ifdef __aarch64__
#define PC(c) ((ucontext_t*)c)->uc_mcontext.pc
#else
#define PC(c) ((ucontext_t*)c)->uc_mcontext.gregs[REG_RIP]
#endif
static unsigned long at[1<<20]; static volatile unsigned n;
static void hit(int s, siginfo_t*i, void*c){ unsigned k=__sync_fetch_and_add(&n,1); if(k<(1<<20)) at[k]=PC(c); }
static void arm(void){ timer_t t; struct sigevent e; memset(&e,0,sizeof e); e.sigev_notify=SIGEV_THREAD_ID; e.sigev_signo=SIGPROF; e._sigev_un._tid=syscall(SYS_gettid);
 struct itimerspec v={{0,50000},{0,50000}}; if(!timer_create(CLOCK_MONOTONIC,&e,&t)) timer_settime(t,0,&v,0); }
struct go{void*(*f)(void*);void*a;}; static void*run(void*p){struct go g=*(struct go*)p; free(p); arm(); return g.f(g.a);}
int pthread_create(pthread_t*t,const pthread_attr_t*a,void*(*f)(void*),void*x){ static int(*real)(pthread_t*,const pthread_attr_t*,void*(*)(void*),void*); if(!real) real=dlsym(RTLD_NEXT,"pthread_create"); struct go*g=malloc(sizeof*g); g->f=f; g->a=x; return real(t,a,run,g);}
__attribute__((constructor)) static void init(void){ struct sigaction s; memset(&s,0,sizeof s); s.sa_sigaction=hit; s.sa_flags=SA_SIGINFO|SA_RESTART; sigaction(SIGPROF,&s,0); if(getenv("PROF_MAIN")) arm(); }
__attribute__((destructor)) static void done(void){ signal(SIGPROF,SIG_IGN); FILE*o=fopen(getenv("PROF_OUT"),"a"),*m=fopen("/proc/self/maps","r"); char l[512]; unsigned long base=0; char exe[256]={0}; readlink("/proc/self/exe",exe,255); while(fgets(l,512,m)) if(strstr(l,exe)){base=strtoul(l,0,16);break;} unsigned k=n<(1<<20)?n:(1<<20); for(unsigned i=0;i<k;i++) fprintf(o,"%lx\n",at[i]-base); fclose(o); }
