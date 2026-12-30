#include <pthread.h>
#include <stdatomic.h>
#include <stdbool.h>
#include <stdint.h>
#include <stdio.h>

static _Atomic uint32_t next, found;

static bool is_prime(uint32_t n) {
    for (uint32_t d = 3; d * d <= n; d += 2)
        if (n % d == 0) return false;
    return (n % 2 == 1 && n > 1) || n == 2;
}

static void *work(void *unused) {
    uint32_t mine = 0;
    for (;;) {
        uint32_t from = atomic_fetch_add_explicit(&next, 1000, memory_order_relaxed);
        if (from >= 4000000) break;
        for (uint32_t n = from; n < from + 1000; n++) mine += is_prime(n);
    }
    atomic_fetch_add_explicit(&found, mine, memory_order_relaxed);
    return unused;
}

int main(void) {
    pthread_t t[2];
    for (int i = 0; i < 2; i++) pthread_create(&t[i], NULL, work, NULL);
    for (int i = 0; i < 2; i++) pthread_join(t[i], NULL);
    printf("%u\n", found);
}
