/* A data race planted on purpose, for the weekly canaries (.github/workflows/canaries.yml): two
 * threads add to one counter with no lock, so ThreadSanitizer has to report it, and
 * tsan-programs.sh, run with TSAN_CANARY naming this file, has to fail. Test-only: never built
 * into fennec or its runtime. */
#include <pthread.h>
#include <stdio.h>

static long counter;

static void *add(void *unused) {
    for (int i = 0; i < 100000; i++) {
        counter++;
    }
    return unused;
}

int main(void) {
    pthread_t first, second;
    pthread_create(&first, NULL, add, NULL);
    pthread_create(&second, NULL, add, NULL);
    pthread_join(first, NULL);
    pthread_join(second, NULL);
    printf("%ld\n", counter);
    return 0;
}
