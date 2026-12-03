/* A read of freed memory, planted on purpose: AddressSanitizer has to report it. The ASan jobs build
 * and run it first (.github/scripts/asan-selfcheck.sh), to show the sanitizer is really on there,
 * and the weekly canaries (.github/workflows/canaries.yml) run it to show a report turns a step red.
 * Test-only: never built into fennec or its runtime. */
#include <stdio.h>
#include <stdlib.h>

int main(void) {
    int *freed = malloc(sizeof *freed);
    *freed = 7;
    free(freed);
    printf("%d\n", *freed);
    return 0;
}
