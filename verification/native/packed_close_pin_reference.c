/* Executable C11 reference for packed-close-pin-v1; not wired into the runtime.
 * Gate storage must outlive all callers, including failed entrants. A release
 * requires a trusted, once-only physical-return receipt; count alone cannot
 * authenticate it. Exactly one external owner may reclaim the payload. */
#include <assert.h>
#include <pthread.h>
#include <sched.h>
#include <stdatomic.h>
#include <stdbool.h>
#include <stdint.h>
#include <stdio.h>
#include <stdlib.h>
#define CLOSED (UINT64_C(1) << 63)
#define MASK (CLOSED - 1)
typedef _Atomic uint64_t gate;
static bool enter(gate *g) {
    uint64_t w = atomic_load_explicit(g, memory_order_relaxed);
    while (!(w & CLOSED) && (w & MASK) != MASK) {
        if (atomic_compare_exchange_weak_explicit(g, &w, w + 1,
                memory_order_acq_rel, memory_order_relaxed)) return true;
    }
    return false;
}
static void close_gate(gate *g) {
    atomic_fetch_or_explicit(g, CLOSED, memory_order_acq_rel);
}
static bool leave(gate *g, bool authenticated) {
    if (!authenticated) return false;
    uint64_t w = atomic_load_explicit(g, memory_order_relaxed);
    while (w & MASK) {
        if (atomic_compare_exchange_weak_explicit(g, &w, w - 1,
                memory_order_acq_rel, memory_order_relaxed)) return true;
    }
    return false;
}
static bool drained(gate *g) {
    return atomic_load_explicit(g, memory_order_acquire) == CLOSED;
}
enum { WORKERS = 4, ROUNDS = 256 };
typedef struct { gate g; atomic_uint ready; atomic_bool release; unsigned *payload; } fixture;
typedef struct { fixture *f; unsigned index; } arg;
static void *worker(void *raw) {
    arg *a = raw;
    fixture *f = a->f;
    bool pinned = enter(&f->g);
    atomic_fetch_add_explicit(&f->ready, 1, memory_order_release);
    while (!atomic_load_explicit(&f->release, memory_order_acquire)) sched_yield();
    if (pinned) {
        f->payload[a->index] = a->index + 1;
        assert(leave(&f->g, true));
    }
    return NULL;
}
int main(void) {
    gate g;
    atomic_init(&g, MASK);
    assert(!enter(&g));
    assert(atomic_load(&g) == MASK);
    close_gate(&g);
    assert(atomic_load(&g) == UINT64_MAX);
    assert(!enter(&g) && !drained(&g));
    assert(!leave(&g, false));
    assert(atomic_load(&g) == UINT64_MAX);
    atomic_store(&g, 0);
    assert(!leave(&g, true));
    close_gate(&g);
    assert(drained(&g) && !leave(&g, true) && !enter(&g));
    for (unsigned r = 0; r < ROUNDS; ++r) {
        fixture f;
        atomic_init(&f.g, 0);
        atomic_init(&f.ready, 0);
        atomic_init(&f.release, false);
        f.payload = calloc(WORKERS, sizeof *f.payload);
        assert(f.payload);
        pthread_t threads[WORKERS];
        arg args[WORKERS];
        for (unsigned i = 0; i < WORKERS; ++i) {
            args[i] = (arg){&f, i};
            assert(!pthread_create(&threads[i], NULL, worker, &args[i]));
        }
        /* Half the rounds guarantee outstanding pins; half race close with admission. */
        if (!(r & 1)) {
            while (atomic_load_explicit(&f.ready, memory_order_acquire) != WORKERS) sched_yield();
            assert(atomic_load(&f.g) == WORKERS);
        }
        close_gate(&f.g);
        close_gate(&f.g);
        assert(!enter(&f.g));
        if (!(r & 1)) assert(!drained(&f.g));
        assert(!leave(&f.g, false));
        atomic_store_explicit(&f.release, true, memory_order_release);
        while (!drained(&f.g)) sched_yield();
        /* Read/free before joining: visibility must come from the gate, not join. */
        for (unsigned i = 0; i < WORKERS; ++i) {
            unsigned v = f.payload[i];
            assert(v == i + 1 || ((r & 1) && v == 0));
        }
        free(f.payload);
        for (unsigned i = 0; i < WORKERS; ++i) assert(!pthread_join(threads[i], NULL));
        assert(drained(&f.g) && !enter(&f.g) && !leave(&f.g, true));
    }
    puts("PACKED_PIN_C11_PASS rounds=256 workers=4");
}
