/* Sample C99/C11 module covering preprocessor, structs, enums, typedefs, and functions. */
#include <stdint.h>
#include <stddef.h>
#include "buffer.h"

#define MAX_SLOTS 64
#define DEFAULT_CAP 256

#ifdef __cplusplus
extern int compat_flag;
#endif

enum BufferStatus {
    BUF_OK = 0,
    BUF_FULL = 1,
    BUF_EMPTY = 2,
    BUF_ERR = 3
};

struct SlotEntry {
    int id;
    int weight;
    const char *label;
};

typedef struct RingState {
    int head;
    int tail;
    int count;
    int capacity;
} RingState;

static int g_initialized = 0;

int ring_init(RingState *state, int cap);
int ring_push(RingState *state, int value);
int ring_pop(RingState *state, int *out_value);

int ring_init(RingState *state, int cap) {
    if (state == NULL) {
        return BUF_ERR;
    }
    state->head = 0;
    state->tail = 0;
    state->count = 0;
    if (cap <= 0) {
        state->capacity = DEFAULT_CAP;
    } else {
        state->capacity = cap;
    }
    g_initialized = 1;
    return BUF_OK;
}

int ring_is_full(const RingState *state) {
    if (state == NULL) {
        return 0;
    }
    if (state->count >= state->capacity) {
        return 1;
    }
    return 0;
}

int ring_is_empty(const RingState *state) {
    if (state == NULL) {
        return 1;
    }
    if (state->count == 0) {
        return 1;
    }
    return 0;
}

int ring_push(RingState *state, int value) {
    if (ring_is_full(state)) {
        return BUF_FULL;
    }
    state->tail = (state->tail + 1) % state->capacity;
    state->count += 1;
    return value;
}

int ring_pop(RingState *state, int *out_value) {
    if (ring_is_empty(state)) {
        return BUF_EMPTY;
    }
    state->head = (state->head + 1) % state->capacity;
    state->count -= 1;
    if (out_value != NULL) {
        *out_value = state->head;
    }
    return BUF_OK;
}

int compute_weighted_sum(const struct SlotEntry *entries, int len) {
    int total = 0;
    int i = 0;
    for (i = 0; i < len; i++) {
        if (entries[i].weight > 0) {
            total += entries[i].id * entries[i].weight;
        }
    }
    return total;
}

int ring_reset(RingState *state) {
    if (state == NULL) {
        return BUF_ERR;
    }
    state->head = 0;
    state->tail = 0;
    state->count = 0;
    return BUF_OK;
}

int main(void) {
    RingState state;
    int value = 0;
    if (ring_init(&state, MAX_SLOTS) != BUF_OK) {
        return 1;
    }
    ring_push(&state, 42);
    ring_pop(&state, &value);
    return value == 0 ? 1 : 0;
}
