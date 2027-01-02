// The App's side of the shared region: it writes decoded microphone audio and reads the speaker audio the
// plug-in's clients play (ds5_shared.h).
#include "ds5_shm.h"

#include <stdlib.h>
#include <time.h>

struct ds5_app {
    void *mem;
    ds5_ring mic;     // this side writes
    ds5_ring speaker; // this side reads
};

ds5_app *ds5_app_attach(void *mem, size_t size) {
    if (!ds5_shm_check(mem, size))
        return NULL;
    ds5_app *a = calloc(1, sizeof *a);
    if (!a)
        return NULL;
    a->mem = mem;
    ds5_shm_mic_view(mem, &a->mic);
    ds5_shm_speaker_view(mem, &a->speaker);
    // Mic audio an earlier App process left queued must not reach the next reader.
    ds5_app_mic_end(a);
    return a;
}

void ds5_app_detach(ds5_app *a) { free(a); }

uint64_t ds5_app_mic_begin(ds5_app *a) {
    if (!a)
        return 0;
    uint64_t now = clock_gettime_nsec_np(CLOCK_MONOTONIC_RAW);
    ds5_shm_set_mic_session(a->mem, ds5_ring_write_pos(&a->mic));
    return now;
}

void ds5_app_mic_end(ds5_app *a) {
    if (a)
        ds5_shm_set_mic_session(a->mem, ds5_ring_write_pos(&a->mic));
}

void ds5_app_mic_write(ds5_app *a, const float *mono, uint32_t frames) {
    if (a && mono)
        ds5_ring_write(&a->mic, mono, frames);
}

uint64_t ds5_app_mic_pulled(ds5_app *a) { return a ? ds5_shm_mic_pulled(a->mem) : 0; }

uint32_t ds5_app_speaker_available(ds5_app *a) { return a ? ds5_ring_available(&a->speaker) : 0; }

uint32_t ds5_app_speaker_read(ds5_app *a, float *mono, uint32_t frames) {
    return a && mono ? ds5_ring_read(&a->speaker, mono, frames) : 0;
}

void ds5_app_speaker_skip(ds5_app *a) {
    if (a)
        ds5_ring_skip_to(&a->speaker, ds5_ring_write_pos(&a->speaker));
}
