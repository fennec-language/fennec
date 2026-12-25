// alias.c: fills three lists in step as a Fennec Table does, with the lists' blocks at the same or at other places in a page
#define _GNU_SOURCE
#include <stdio.h>
#include <stdlib.h>
#include <stdint.h>
#include <string.h>
#include <time.h>
#include <sys/mman.h>
#define N 200000
#define B __asm__ volatile("":::"memory")
struct table { long a,b; long *units; long *gens; long live, from; };
static double now(void){struct timespec t;clock_gettime(CLOCK_MONOTONIC,&t);return t.tv_sec*1e6+t.tv_nsec*1e-3;}
__attribute__((noinline)) static void fill(struct table*t,long**idsp){
  for(long i=0;i<N;i++){
    long*g=t->gens; B; if(g[0]!=1) abort(); long*u=t->units; B; if(u[0]!=1) abort(); B;
    long n=u[2]; B; if(n>=u[3]||u[0]!=1) abort(); u[2]=n+1; B; u[4+2*n]=i; u[5+2*n]=1; B;
    g=t->gens; B; long m=g[2]; B; if(m>=g[3]||g[0]!=1) abort(); g[2]=m+1; B; g[4+m]=i; B; t->live++; t->from=n+1; B;
    long*d=*idsp; d[2*i]=n<<32; d[2*i+1]=i; B; }
}
int main(void){
  char*m=mmap(0,64<<20,3,MAP_PRIVATE|MAP_ANONYMOUS,-1,0); madvise(m,64<<20,MADV_HUGEPAGE); m=(char*)(((uintptr_t)m+(2<<20))&~((2ul<<20)-1)); memset(m,1,60<<20);
  int at[][3]={{0,0,0},{0,64,128},{0,512,1024},{0,2048,0},{0,1024,2048},{0,0,0},{64,2112,1088}};
  double best[8]; for(int k=0;k<7;k++) best[k]=1e9;
  for(int r=0;r<60;r++) for(int k=0;k<7;k++){
    long*u=(long*)(m+at[k][0]),*g=(long*)(m+(8<<20)+at[k][1]),*d=(long*)(m+(16<<20)+at[k][2]);
    u[0]=g[0]=1; u[2]=g[2]=0; u[3]=g[3]=262144; struct table t={0,0,u,g,0,0};
    double s=now(); fill(&t,&d); s=now()-s; if(s<best[k]) best[k]=s; }
  for(int k=0;k<7;k++) printf("ALIAS blocks at +%d +%d +%d: %.0f us\n",at[k][0],at[k][1],at[k][2],best[k]);
}
