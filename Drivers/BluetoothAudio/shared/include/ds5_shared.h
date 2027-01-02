// Shared contract between the three processes of DS Control's Bluetooth audio:
//
//   - the HAL plug-in (runs as _coreaudiod inside coreaudiod's driver host; publishes "DualSense Microphone" and
//     "DualSense Speaker" to other apps),
//   - the App (DS Control; the controller's only HID reader and writer: it decodes the microphone's Opus packets into
//     the mic ring and encodes the speaker ring into the packets it sends),
//   - the root helper ds-control-audiod, embedded in the App and registered with SMAppService. coreaudiod cannot
//     reach a user process, so the helper owns the shared region and relays the plug-in's IO to the App as leases.
//
// Transport:
//   - Control: XPC over the mach service DS5_HELPER_MACH_SERVICE (declared in the plug-in Info.plist under
//     AudioServerPlugIn_MachServices and in the helper's launchd plist under MachServices).
//   - Audio: one shared memory region created and formatted by the helper, handed to both peers as an xpc_shmem in
//     the "hello" reply. Two lock-free SPSC rings: speaker (plug-in writes, App reads) and mic (App writes, plug-in
//     reads).
//
// XPC messages are dictionaries with a string under DS5_XPC_OP. The helper classifies a peer by its effective uid:
// root or _coreaudiod is the plug-in, anyone else must be DS Control signed like the helper itself.
//   plug-in -> helper (each expects a reply dictionary):
//     "hello"          reply: DS5_XPC_SHM (xpc_shmem), DS5_XPC_CONNECTED (bool), DS5_XPC_STATUS (int64)
//     "speaker_start"  reply: DS5_XPC_STATUS (int64, a ds5_status); the App is asked to play the speaker ring
//     "speaker_stop"   reply: DS5_XPC_STATUS
//     "mic_start"      reply: DS5_XPC_STATUS; DS5_OK means the App holds a Bluetooth controller and was asked to
//                      capture. Audio follows asynchronously; until then the plug-in reads silence.
//     "mic_stop"       reply: DS5_XPC_STATUS
//   helper -> plug-in (no reply):
//     "presence"       DS5_XPC_CONNECTED (bool): the App runs and holds a Bluetooth DualSense
//   App -> helper:
//     "hello"          DS5_XPC_BUILD (string). reply: DS5_XPC_SHM, DS5_XPC_STATUS, DS5_XPC_BUILD (the helper's);
//                      when the builds differ the helper exits after replying so launchd starts the new binary.
//     "presence"       DS5_XPC_CONNECTED (bool), no reply
//     "link"           DS5_XPC_FAST (bool): hold or release the 7.5 ms Bluetooth link rhythm, no reply
//     "capture"        DS5_XPC_STATE (string, for the helper's log), no reply
//   helper -> App (no reply):
//     "lease"          DS5_XPC_MIC (bool), DS5_XPC_SPEAKER (bool): what the plug-in's clients currently need
// One peer of each kind is active: the latest to complete hello. When the App goes away the helper releases the
// link rhythm and reports the controller gone; when the plug-in goes away its leases end.
#pragma once

#include <stdbool.h>
#include <stddef.h>
#include <stdint.h>

#ifdef __cplusplus
extern "C" {
#endif

#define DS5_SAMPLE_RATE 48000u

typedef enum {
    DS5_OK = 0,
    DS5_ERR_NO_DEVICE = -1, // no App, or the App holds no Bluetooth DualSense
    DS5_ERR_EXCLUSIVE = -2, // kept for the plug-in's log text; the helper does not send it
    DS5_ERR_IO = -3,        // not the active peer, or a malformed request
} ds5_status;

#define DS5_HELPER_MACH_SERVICE "com.hanyd.ds-control.audio"

#define DS5_XPC_OP "op"
#define DS5_XPC_STATUS "status"
#define DS5_XPC_CONNECTED "connected"
#define DS5_XPC_SHM "shm"
#define DS5_XPC_BUILD "build"
#define DS5_XPC_FAST "fast"
#define DS5_XPC_STATE "state"
#define DS5_XPC_MIC "mic"
#define DS5_XPC_SPEAKER "speaker"

#define DS5_OP_HELLO "hello"
#define DS5_OP_SPEAKER_START "speaker_start"
#define DS5_OP_SPEAKER_STOP "speaker_stop"
#define DS5_OP_MIC_START "mic_start"
#define DS5_OP_MIC_STOP "mic_stop"
#define DS5_OP_PRESENCE "presence"
#define DS5_OP_LINK "link"
#define DS5_OP_CAPTURE "capture"
#define DS5_OP_LEASE "lease"

// ---- Shared memory region -------------------------------------------------------------------------------------
// Byte size of the region (a multiple of the VM page size). Allocate with mmap/mach_vm_allocate, page-aligned.
size_t ds5_shm_size(void);
// Helper: initialize a zeroed region of ds5_shm_size() bytes. Returns false on bad size.
bool ds5_shm_format(void *mem, size_t size);
// Peers: validate a mapped region (magic, version, size) before attaching.
bool ds5_shm_check(const void *mem, size_t size);

// ---- Plug-in side real-time port --------------------------------------------------------------------------------
// A process-local view over a formatted region. attach/detach allocate and are NOT real-time safe.
// The region must stay mapped until after ds5_port_detach.
typedef struct ds5_port ds5_port;
ds5_port *ds5_port_attach(void *mem, size_t size); // NULL if ds5_shm_check fails
void ds5_port_detach(ds5_port *p);

// Real-time safe (no locks, allocation, logging or syscalls). One writer thread and one reader thread.
// Speaker: interleaved stereo float32 @ 48 kHz -> mono downmix (L+R)/2 * gain (0 when muted) -> +6 dB makeup gain
// through a tanh soft limiter -> speaker ring.
void ds5_port_speaker_write(ds5_port *p, const float *stereo, uint32_t frames, float gain, bool mute);
// Mic: copies up to `frames` mono samples and zero-fills the shortfall. Audio starts once 120 ms is queued after a
// new mic session; an underrun leaves a gap only as long as the missing audio, with a short fade on each side.
// Returns the number of frames that carried audio.
uint32_t ds5_port_mic_read(ds5_port *p, float *mono, uint32_t frames);
// Monotonic time (CLOCK_MONOTONIC_RAW ns) of the plug-in's latest mic read that delivered audio; 0 for none yet.
// The App's CaptureReady needs it to be later than the session start: the HAL is really pulling audio.
uint64_t ds5_shm_mic_pulled(const void *mem);

// ---- App side ---------------------------------------------------------------------------------------------------
// The App's view: mic writer, speaker reader. Same threading rules as ds5_port (one writer, one reader).
typedef struct ds5_app ds5_app;
ds5_app *ds5_app_attach(void *mem, size_t size); // NULL if ds5_shm_check fails
void ds5_app_detach(ds5_app *a);
// Starts a mic session: the plug-in drops older audio and prebuffers again. Returns the session's start time
// (CLOCK_MONOTONIC_RAW ns), to compare with ds5_shm_mic_pulled.
uint64_t ds5_app_mic_begin(ds5_app *a);
// Ends the mic session: what is still queued is dropped, so the next client to read cannot receive it.
void ds5_app_mic_end(ds5_app *a);
void ds5_app_mic_write(ds5_app *a, const float *mono, uint32_t frames);
uint64_t ds5_app_mic_pulled(ds5_app *a);
// Speaker: frames queued by the plug-in, and a read of up to `frames` of them. Skip drops everything queued.
uint32_t ds5_app_speaker_available(ds5_app *a);
uint32_t ds5_app_speaker_read(ds5_app *a, float *mono, uint32_t frames);
void ds5_app_speaker_skip(ds5_app *a);

#ifdef __cplusplus
}
#endif
