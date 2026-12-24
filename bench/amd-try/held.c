// Holds 1 GB of address space, unused, from before `main`, as a Fennec program's stack does.
#include <sys/mman.h>
__attribute__((constructor)) static void hold(void) {
    mmap(0, 1UL << 30, PROT_READ | PROT_WRITE, MAP_PRIVATE | MAP_ANONYMOUS | MAP_NORESERVE, -1, 0);
}
