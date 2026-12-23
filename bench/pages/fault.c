#include <stdio.h>
#include <string.h>
#include <sys/mman.h>
#include <time.h>
#ifndef MADV_POPULATE_WRITE
#define MADV_POPULATE_WRITE 23
#endif
static double now(){struct timespec t;clock_gettime(CLOCK_MONOTONIC,&t);return t.tv_sec*1e6+t.tv_nsec/1e3;}
int main(){
  size_t n=8<<20;
  for(int r=0;r<3;r++){
    char*p=mmap(0,n,3,MAP_PRIVATE|MAP_ANONYMOUS|MAP_NORESERVE,-1,0); madvise(p,n,MADV_NOHUGEPAGE);
    double a=now(); for(size_t i=0;i<n;i+=4096)p[i]=1; double b=now();
    printf("touch %.3f us/page  ",(b-a)/(n/4096)); munmap(p,n);
    for(size_t c=16384;c<=1<<20;c*=4){ p=mmap(0,n,3,MAP_PRIVATE|MAP_ANONYMOUS|MAP_NORESERVE,-1,0); madvise(p,n,MADV_NOHUGEPAGE);
      a=now(); int e=0; for(size_t i=0;i<n;i+=c)e|=madvise(p+i,c,MADV_POPULATE_WRITE); b=now();
      printf("populate %zuK %.3f(%d)  ",c>>10,(b-a)/(n/4096),e); munmap(p,n);}
    p=mmap(0,n+(2<<20),3,MAP_PRIVATE|MAP_ANONYMOUS|MAP_NORESERVE,-1,0); char*q=(char*)(((size_t)p+(2<<20)-1)&~((size_t)(2<<20)-1)); madvise(q,n,MADV_HUGEPAGE);
    a=now(); for(size_t i=0;i<n;i+=4096)q[i]=1; b=now(); printf("huge %.3f\n",(b-a)/(n/4096)); munmap(p,n+(2<<20));
  }}
