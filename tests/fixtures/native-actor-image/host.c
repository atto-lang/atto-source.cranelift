/* A one-actor stand-in for the runtime a native actor image imports. It keeps
 * the rules an image depends on: field initialization is single-use, only
 * writable fields accept writes, and any call can be refused. */
#include <stdint.h>
#include <string.h>

enum { FIELDS = 3 };
static int64_t value[FIELDS];
static int initialized[FIELDS], writable[FIELDS];
static int64_t frame;
static int frame_live, panics, writes, calls, refuse_at;

static int admit(void) { return ++calls != refuse_at; }
static int turn_ok(void* heap, uint64_t domain, uint64_t epoch, uint64_t i) {
    return heap == (void*)value && domain == 11 && epoch == 22 && i < FIELDS;
}

int ores_actor_i64_heap_field_try_init(void* h, uint64_t d, uint64_t e, uint64_t i, int64_t v, int w) {
    if (!admit() || !turn_ok(h, d, e, i) || initialized[i]) return 0;
    value[i] = v; initialized[i] = 1; writable[i] = w;
    return 1;
}
int ores_actor_i64_heap_field_try_read(void* h, uint64_t d, uint64_t e, uint64_t i, int64_t* out) {
    if (!admit() || !turn_ok(h, d, e, i) || !initialized[i]) return 0;
    *out = value[i];
    return 1;
}
int ores_actor_i64_heap_field_try_write(void* h, uint64_t d, uint64_t e, uint64_t i, int64_t v) {
    if (!admit() || !turn_ok(h, d, e, i) || !initialized[i] || !writable[i]) return 0;
    value[i] = v; ++writes;
    return 1;
}
int oreslang_source_actor_frame_push(void) { return admit() && !frame_live ? (frame_live = 1) : 0; }
int oreslang_source_actor_frame_store_i64(int64_t v) { return admit() && frame_live ? (frame = v, 1) : 0; }
int oreslang_source_actor_frame_load_i64(int64_t* out) { return admit() && frame_live ? (*out = frame, 1) : 0; }
int oreslang_source_actor_frame_pop(void) { return admit() && frame_live ? (frame_live = 0, 1) : 0; }
void oreslang_source_actor_panic(void) { ++panics; }

/* Test controls. refuse: which following host call to refuse, or 0 for none. */
void host_begin(int refuse) { frame_live = panics = writes = calls = 0; refuse_at = refuse; }
int host_reset(void) { memset(initialized, 0, sizeof initialized); host_begin(0); return 0; }
void* host_heap(void) { return value; }
int64_t host_value(int i) { return value[i]; }
int host_writable(int i) { return writable[i]; }
int host_panics(void) { return panics; }
int host_writes(void) { return writes; }
int host_calls(void) { return calls; }
int host_frame_live(void) { return frame_live; }
