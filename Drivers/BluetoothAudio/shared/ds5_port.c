#include "ds5_shm.h"

#include <math.h>
#include <stdlib.h>
#include <string.h>
#include <time.h>

struct ds5_port {
    void *mem;
    ds5_ring speaker; // this port is the writer
    ds5_ring mic;     // this port is the reader
    // Reader-side state, process-local.
    uint64_t mic_session_seen;
    bool mic_primed;
    bool mic_gap;      // the previous read ended in silence
    uint32_t mic_dry;  // frames asked for by consecutive reads that found nothing
};

ds5_port *ds5_port_attach(void *mem, size_t size) {
    if (!ds5_shm_check(mem, size))
        return NULL;
    ds5_port *p = calloc(1, sizeof *p);
    if (!p)
        return NULL;
    p->mem = mem;
    ds5_shm_speaker_view(mem, &p->speaker);
    ds5_shm_mic_view(mem, &p->mic);
    // Mic audio queued before this attach belongs to an earlier reader: start at the newest sample.
    p->mic_session_seen = ds5_shm_mic_session(mem);
    ds5_ring_skip_to(&p->mic, ds5_ring_write_pos(&p->mic));
    p->mic_primed = false;
    p->mic_gap = true;
    return p;
}

void ds5_port_detach(ds5_port *p) {
    free(p);
}

// mono[i] = tanh(DS5_SPEAKER_BOOST * (L + R) / 2 * gain): +6 dB makeup gain through a soft limiter, so the output
// never leaves [-1, 1]. NaN becomes 0.
static void downmix_boost(const float *stereo, float *mono, uint32_t frames, float gain) {
    for (uint32_t i = 0; i < frames; i++) {
        float v = (stereo[2 * i] + stereo[2 * i + 1]) * 0.5f * gain;
        mono[i] = isnan(v) ? 0.0f : tanhf(DS5_SPEAKER_BOOST * v);
    }
}

void ds5_port_speaker_write(ds5_port *p, const float *stereo, uint32_t frames, float gain, bool mute) {
    if (!p || !stereo)
        return;
    if (frames > p->speaker.bound) {
        // Only the newest `bound` frames would survive in the ring anyway.
        stereo += 2 * (size_t)(frames - p->speaker.bound);
        frames = p->speaker.bound;
    }
    if (mute)
        gain = 0.0f;
    float mono[DS5_SPEAKER_WRITE_CHUNK];
    while (frames > 0) {
        uint32_t n = frames < DS5_SPEAKER_WRITE_CHUNK ? frames : DS5_SPEAKER_WRITE_CHUNK;
        downmix_boost(stereo, mono, n, gain);
        ds5_ring_write(&p->speaker, mono, n);
        stereo += 2 * (size_t)n;
        frames -= n;
    }
}

// Fades the first (in) or last (out) DS5_MIC_FADE_FRAMES of `frames` samples linearly from or to silence.
static void ramp(float *mono, uint32_t frames, bool in) {
    uint32_t n = frames < DS5_MIC_FADE_FRAMES ? frames : DS5_MIC_FADE_FRAMES;
    float *edge = in ? mono : mono + (frames - n);
    for (uint32_t i = 0; i < n; i++)
        edge[i] *= (float)(in ? i : n - 1 - i) / (float)n;
}

uint32_t ds5_port_mic_read(ds5_port *p, float *mono, uint32_t frames) {
    if (!mono || frames == 0)
        return 0;
    if (!p) {
        memset(mono, 0, frames * sizeof *mono);
        return 0;
    }
    uint64_t session = ds5_shm_mic_session(p->mem);
    if (session != p->mic_session_seen) {
        // A new mic session started: drop what is left of the previous one and prebuffer again.
        p->mic_session_seen = session;
        ds5_ring_skip_to(&p->mic, session);
        p->mic_primed = false;
        p->mic_gap = true;
    }
    if (!p->mic_primed) {
        if (ds5_ring_available(&p->mic) < DS5_MIC_PREBUFFER_FRAMES) {
            memset(mono, 0, frames * sizeof *mono);
            p->mic_gap = true;
            return 0;
        }
        p->mic_primed = true;
        p->mic_dry = 0;
    }
    uint32_t got = ds5_ring_read(&p->mic, mono, frames);
    if (got > 0) {
        atomic_store_explicit(&((ds5_shm_layout *)p->mem)->header.mic_pulled,
                              clock_gettime_nsec_np(CLOCK_MONOTONIC_RAW), memory_order_release);
        p->mic_dry = 0;
        if (p->mic_gap)
            ramp(mono, got, true);
    }
    p->mic_gap = got < frames;
    if (got < frames) {
        // Underrun. Late packets usually arrive together a moment later: keep reading, so the gap is only as
        // long as the delay and the audio queued behind it deepens the buffer by that much. Prebuffering again
        // here would add a second gap. Only a stream that has stopped goes back to prebuffering.
        ramp(mono, got, false);
        memset(mono + got, 0, (frames - got) * sizeof *mono);
        if (got == 0) {
            p->mic_dry += frames;
            if (p->mic_dry >= DS5_MIC_DRY_FRAMES)
                p->mic_primed = false;
        }
    }
    return got;
}
