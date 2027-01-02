//! Bluetooth audio bridge: XPC to the root helper `ds-audiod`, the shared-memory audio rings,
//! and the Opus mic decoder / speaker encoder from `Drivers/BluetoothAudio`.
//!
//! Wire contract: `Drivers/BluetoothAudio/shared/include/ds5_shared.h` and
//! `Drivers/BluetoothAudio/codec/include/ds5_codec.h` (compiled into `ds_pad_audio` by
//! `src-tauri/build.rs`). The helper owns the shared region; this side attaches with
//! `ds5_app_attach`, writes decoded microphone PCM into the mic ring, and reads queued speaker
//! PCM from the speaker ring.
//!
//! Threads:
//! * A dedicated manager thread connects to `com.hanyd.ds-control.audio`, performs the blocking
//!   `hello` handshake, maps the `xpc_shmem`, reconnects after 2 s when the helper goes away, and
//!   tears everything down on drop.
//! * XPC connection events (helper-pushed `lease`) arrive on a private serial dispatch queue.
//!   Callbacks (`lease`, `connection`, `voice_pcm`) are invoked on those threads; they must not
//!   block for long and must not panic.
//! * The microphone path is called synchronously from the HID thread: `handle_mic_report` decodes
//!   under `parking_lot::Mutex`, writes to the shared mic ring and hands the PCM to the voice
//!   callback outside the locks.
//!
//! No `#[link(name = "xpc")]` is needed on macOS: the XPC C API is re-exported by libSystem.
//! CoreAudio/CoreFoundation/AudioToolbox frameworks and `ds_pad_audio`/`ds_opus` are linked by
//! `src-tauri/build.rs`.

#[cfg(target_os = "macos")]
mod imp {

    use std::ffi::{c_char, c_int, c_void, CStr, CString};
    use std::os::unix::fs::PermissionsExt;
    use std::path::{Path, PathBuf};
    use std::process::Command;
    use std::ptr;
    use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
    use std::sync::Arc;
    use std::thread::{self, JoinHandle};
    use std::time::{Duration, Instant};

    use parking_lot::{Condvar, Mutex};

    // MARK: - Contract constants (ds5_shared.h / ds5_codec.h)

    /// Mach service advertised by the root helper (`DS5_HELPER_MACH_SERVICE`).
    pub const HELPER_MACH_SERVICE: &str = "com.hanyd.ds-control.audio";
    /// Installed root helper binary.
    pub const HELPER_PATH: &str = "/Library/PrivilegedHelperTools/com.hanyd.ds-control.audiod";
    /// Installed HAL plug-in bundle.
    pub const HAL_PLUGIN_PATH: &str = "/Library/Audio/Plug-Ins/HAL/DSControlNextAudio.driver";

    /// One decoded or concealed microphone Opus frame block is 480 frames; a malformed packet can
    /// decode up to 960. The C decoder pushes blocks through its sink in stream order.
    pub const MIC_REPORT_MIN_LEN: usize = 74; // DS5_MIC_REPORT_MIN_LEN = 3 + 71
    /// Speaker report geometry: two 31-byte Opus frames cover 1024 mono samples at 48 kHz.
    pub const SPEAKER_FRAMES_PER_REPORT: usize = 1024;
    /// Bytes in one speaker Opus frame (DS5_SPEAKER_OPUS_BYTES).
    pub const SPEAKER_OPUS_BYTES: usize = 31;
    /// Bytes handed to `BluetoothComposer::next`: two 31-byte frames.
    pub const SPEAKER_FRAME_BYTES: usize = 62;
    /// Frames the speaker ring collects before playback starts (DS5_SPEAKER_PREBUFFER_FRAMES).
    pub const SPEAKER_PREBUFFER_FRAMES: u32 = 2048;

    const XPC_CONNECTION_MACH_SERVICE_PRIVILEGED: u64 = 1 << 1;
    const RECONNECT_DELAY: Duration = Duration::from_secs(2);

    const K_OP: &CStr = c"op";
    const K_STATUS: &CStr = c"status";
    const K_SHM: &CStr = c"shm";
    const K_BUILD: &CStr = c"build";
    const K_CONNECTED: &CStr = c"connected";
    const K_FAST: &CStr = c"fast";
    const K_STATE: &CStr = c"state";
    const K_MIC: &CStr = c"mic";
    const K_SPEAKER: &CStr = c"speaker";

    const OP_HELLO: &CStr = c"hello";
    const OP_PRESENCE: &CStr = c"presence";
    const OP_LINK: &CStr = c"link";
    const OP_CAPTURE: &CStr = c"capture";
    const OP_LEASE: &str = "lease";

    // MARK: - C bindings: ds5_shared.h / ds5_codec.h

    #[repr(C)]
    struct Ds5MicDecoder {
        dec: *mut c_void,
        last_counter: c_int,
    }

    #[repr(C)]
    #[derive(Clone, Copy, Default)]
    struct Ds5MicResult {
        received: u32,
        concealed: u32,
        reset: bool,
    }

    #[repr(C)]
    #[derive(Clone, Copy, Default)]
    struct Ds5SpeakerTick {
        read: u32,
        play: bool,
        primed: bool,
    }

    type Ds5PcmSink = extern "C" fn(ctx: *mut c_void, pcm: *const f32, frames: u32);

    extern "C" {
        fn ds5_app_attach(mem: *mut c_void, size: usize) -> *mut c_void;
        fn ds5_app_detach(app: *mut c_void);
        fn ds5_app_mic_begin(app: *mut c_void) -> u64;
        fn ds5_app_mic_end(app: *mut c_void);
        fn ds5_app_mic_write(app: *mut c_void, mono: *const f32, frames: u32);
        fn ds5_app_mic_pulled(app: *mut c_void) -> u64;
        fn ds5_app_speaker_available(app: *mut c_void) -> u32;
        fn ds5_app_speaker_read(app: *mut c_void, mono: *mut f32, frames: u32) -> u32;
        fn ds5_app_speaker_skip(app: *mut c_void);

        fn ds5_is_mic_report(report: *const u8, len: usize) -> bool;
        fn ds5_mic_decoder_init(m: *mut Ds5MicDecoder) -> bool;
        fn ds5_mic_decoder_free(m: *mut Ds5MicDecoder);
        fn ds5_mic_decoder_reset(m: *mut Ds5MicDecoder);
        fn ds5_mic_decoder_push(
            m: *mut Ds5MicDecoder,
            report: *const u8,
            len: usize,
            sink: Ds5PcmSink,
            ctx: *mut c_void,
        ) -> Ds5MicResult;

        fn ds5_speaker_encoder_create() -> *mut c_void;
        fn ds5_speaker_encoder_reset(enc: *mut c_void);
        fn ds5_speaker_encode_report(
            enc: *mut c_void,
            mono: *const f32,
            frame1: *mut u8,
            frame2: *mut u8,
        ) -> bool;
        fn ds5_speaker_tick_decide(primed: bool, available: u32) -> Ds5SpeakerTick;
        fn opus_encoder_destroy(enc: *mut c_void);

        fn munmap(addr: *mut c_void, len: usize) -> c_int;
    }

    // MARK: - C bindings: XPC / dispatch / blocks

    extern "C" {
        fn xpc_connection_create_mach_service(
            name: *const c_char,
            targetq: *mut c_void,
            flags: u64,
        ) -> *mut c_void;
        fn xpc_connection_set_event_handler(connection: *mut c_void, handler: *const c_void);
        fn xpc_connection_activate(connection: *mut c_void);
        fn xpc_connection_cancel(connection: *mut c_void);
        fn xpc_connection_send_message(connection: *mut c_void, message: *mut c_void);
        fn xpc_connection_send_message_with_reply_sync(
            connection: *mut c_void,
            message: *mut c_void,
        ) -> *mut c_void;

        fn xpc_dictionary_create(
            keys: *const *const c_char,
            values: *const *mut c_void,
            count: usize,
        ) -> *mut c_void;
        fn xpc_dictionary_set_bool(dict: *mut c_void, key: *const c_char, value: bool);
        fn xpc_dictionary_set_string(dict: *mut c_void, key: *const c_char, value: *const c_char);
        fn xpc_dictionary_get_bool(dict: *mut c_void, key: *const c_char) -> bool;
        fn xpc_dictionary_get_string(dict: *mut c_void, key: *const c_char) -> *const c_char;
        fn xpc_dictionary_get_value(dict: *mut c_void, key: *const c_char) -> *mut c_void;
        fn xpc_dictionary_get_int64(dict: *mut c_void, key: *const c_char) -> i64;
        fn xpc_get_type(object: *mut c_void) -> *const c_void;
        fn xpc_release(object: *mut c_void);
        fn xpc_shmem_map(shmem: *mut c_void, region: *mut *mut c_void) -> usize;

        fn dispatch_queue_create(label: *const c_char, attr: *mut c_void) -> *mut c_void;
        fn dispatch_release(object: *mut c_void);

        static _xpc_type_dictionary: u8;
        static _xpc_type_error: u8;
        static _xpc_type_shmem: u8;
        static _NSConcreteStackBlock: u8;
    }

    // MARK: - C bindings: CoreFoundation property-list reader

    const K_CF_STRING_ENCODING_UTF8: u32 = 0x0800_0100;
    const K_CF_PROPERTY_LIST_IMMUTABLE: usize = 0;

    extern "C" {
        fn CFDataCreate(allocator: *const c_void, bytes: *const u8, length: isize)
            -> *const c_void;
        fn CFPropertyListCreateWithData(
            allocator: *const c_void,
            data: *const c_void,
            options: usize,
            format: *mut c_void,
            error: *mut *mut c_void,
        ) -> *const c_void;
        fn CFStringCreateWithCString(
            allocator: *const c_void,
            string: *const c_char,
            encoding: u32,
        ) -> *const c_void;
        fn CFDictionaryGetValue(dict: *const c_void, key: *const c_void) -> *const c_void;
        fn CFGetTypeID(cf: *const c_void) -> usize;
        fn CFDictionaryGetTypeID() -> usize;
        fn CFStringGetTypeID() -> usize;
        fn CFStringGetLength(string: *const c_void) -> isize;
        fn CFStringGetMaximumSizeForEncoding(length: isize, encoding: u32) -> isize;
        fn CFStringGetCString(
            string: *const c_void,
            buffer: *mut c_char,
            buffer_size: isize,
            encoding: u32,
        ) -> u8;
        fn CFRelease(cf: *const c_void);
    }

    fn is_xpc_dictionary(object: *mut c_void) -> bool {
        if object.is_null() {
            return false;
        }
        unsafe { xpc_get_type(object) == ptr::addr_of!(_xpc_type_dictionary) as *const c_void }
    }

    fn is_xpc_error(object: *mut c_void) -> bool {
        if object.is_null() {
            return false;
        }
        unsafe { xpc_get_type(object) == ptr::addr_of!(_xpc_type_error) as *const c_void }
    }

    fn is_xpc_shmem(object: *mut c_void) -> bool {
        if object.is_null() {
            return false;
        }
        unsafe { xpc_get_type(object) == ptr::addr_of!(_xpc_type_shmem) as *const c_void }
    }

    // Minimal Objective-C block ABI so `xpc_connection_set_event_handler` can be called from Rust
    // without adding a C shim. The stack block is copied synchronously by XPC; the copy/dispose
    // helpers retain and release the `Arc<Inner>` captured in the block.
    const BLOCK_HAS_COPY_DISPOSE: i32 = 1 << 25;

    #[repr(C)]
    struct BlockDescriptor {
        reserved: usize,
        size: usize,
        copy: Option<unsafe extern "C" fn(*mut c_void, *const c_void)>,
        dispose: Option<unsafe extern "C" fn(*const c_void)>,
    }

    #[repr(C)]
    struct HandlerBlock {
        isa: *const c_void,
        flags: i32,
        reserved: i32,
        invoke: unsafe extern "C" fn(*mut HandlerBlock, *mut c_void),
        descriptor: *const BlockDescriptor,
        inner: usize,
        generation: u64,
    }

    unsafe extern "C" fn handler_block_copy(dst: *mut c_void, src: *const c_void) {
        if dst.is_null() || src.is_null() {
            return;
        }
        let source = &*(src as *const HandlerBlock);
        let destination = &mut *(dst as *mut HandlerBlock);
        destination.inner = source.inner;
        destination.generation = source.generation;
        if source.inner != 0 {
            Arc::increment_strong_count(source.inner as *const Inner);
        }
    }

    unsafe extern "C" fn handler_block_dispose(block: *const c_void) {
        if block.is_null() {
            return;
        }
        let block = &*(block as *const HandlerBlock);
        if block.inner != 0 {
            Arc::decrement_strong_count(block.inner as *const Inner);
        }
    }

    static HANDLER_DESCRIPTOR: BlockDescriptor = BlockDescriptor {
        reserved: 0,
        size: std::mem::size_of::<HandlerBlock>(),
        copy: Some(handler_block_copy),
        dispose: Some(handler_block_dispose),
    };

    unsafe extern "C" fn event_handler_invoke(block: *mut HandlerBlock, event: *mut c_void) {
        if block.is_null() || event.is_null() {
            return;
        }
        let block = &*block;
        if block.inner == 0 {
            return;
        }
        let inner = &*(block.inner as *const Inner);
        let generation = block.generation;
        let _ = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
            inner.handle_xpc_event(event, generation);
        }));
    }

    unsafe fn install_event_handler(connection: *mut c_void, inner: &Arc<Inner>, generation: u64) {
        let raw = Arc::into_raw(Arc::clone(inner)) as usize;
        let mut block = HandlerBlock {
            isa: ptr::addr_of!(_NSConcreteStackBlock) as *const c_void,
            flags: BLOCK_HAS_COPY_DISPOSE,
            reserved: 0,
            invoke: event_handler_invoke,
            descriptor: &HANDLER_DESCRIPTOR,
            inner: raw,
            generation,
        };
        // XPC copies the block synchronously (Block_copy invokes `handler_block_copy`).
        xpc_connection_set_event_handler(
            connection,
            &mut block as *mut HandlerBlock as *const c_void,
        );
        // Release the stack block's own reference; the copied heap block owns another one.
        Arc::decrement_strong_count(raw as *const Inner);
    }

    // MARK: - Callback types

    /// A helper lease change: `(mic, speaker)`.
    pub type LeaseCallback = Arc<dyn Fn(bool, bool) + Send + Sync + 'static>;
    /// Decoded or forwarded 48 kHz mono microphone PCM for the voice loudness meter / light bar.
    pub type VoicePcmCallback = Arc<dyn Fn(&[f32]) + Send + Sync + 'static>;
    /// Helper connection state changes (`true` after a successful hello with a mapped region).
    pub type ConnectionCallback = Arc<dyn Fn(bool) + Send + Sync + 'static>;

    #[derive(Default)]
    struct Callbacks {
        lease: Option<LeaseCallback>,
        voice_pcm: Option<VoicePcmCallback>,
        connection: Option<ConnectionCallback>,
    }

    // MARK: - Opus wrappers

    /// Result of feeding one Bluetooth microphone report to the gap-concealing decoder.
    #[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
    pub struct MicDecodeStats {
        /// `1` when the report's Opus packet decoded.
        pub received: u32,
        /// PLC frames synthesized (counter-gap concealment + 1 if the packet failed to decode).
        pub concealed: u32,
        /// The decoder was reset for a large gap or a repeated counter.
        pub reset: bool,
    }

    struct SinkContext<'a, F: FnMut(&[f32])> {
        sink: &'a mut F,
    }

    extern "C" fn mic_pcm_trampoline<F: FnMut(&[f32])>(
        ctx: *mut c_void,
        pcm: *const f32,
        frames: u32,
    ) {
        if ctx.is_null() || pcm.is_null() || frames == 0 {
            return;
        }
        let context = unsafe { &mut *(ctx as *mut SinkContext<'_, F>) };
        let samples = unsafe { std::slice::from_raw_parts(pcm, frames as usize) };
        // The C decoder must not unwind through our closure boundary.
        let _ = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
            let sink: &mut F = &mut *context.sink;
            sink(samples);
        }));
    }

    /// Safe owner of `ds5_mic_decoder` (Opus decoder with upstream gap concealment).
    ///
    /// `push` expects a Bluetooth input report for which `ds5_is_mic_report` is true; it invokes
    /// `sink` once per decoded or concealed PCM block (480 frames, or up to 960 for a short frame)
    /// in stream order. The decoder is used by one thread at a time (in `XpcAudio` it is protected
    /// by a `parking_lot::Mutex` and called from the HID thread).
    pub struct MicDecoder {
        decoder: Ds5MicDecoder,
        initialized: bool,
    }

    // The decoder only holds an OpusDecoder pointer owned exclusively by this value.
    unsafe impl Send for MicDecoder {}

    impl MicDecoder {
        /// Allocate the Opus decoder. Returns a human-readable error when Opus allocation fails.
        pub fn new() -> Result<Self, String> {
            let mut decoder = Ds5MicDecoder {
                dec: ptr::null_mut(),
                last_counter: -1,
            };
            let ok = unsafe { ds5_mic_decoder_init(&mut decoder) };
            if ok && !decoder.dec.is_null() {
                Ok(Self {
                    decoder,
                    initialized: true,
                })
            } else {
                Err("Opus 麦克风解码器初始化失败".to_string())
            }
        }

        /// Reset Opus state and the mic session counter (new capture session).
        pub fn reset(&mut self) {
            if self.initialized {
                unsafe { ds5_mic_decoder_reset(&mut self.decoder) };
            }
        }

        /// Decode one microphone report, handing each PCM block to `sink`. Reports that are not
        /// microphone frames are ignored and return zeroed stats.
        pub fn push<F: FnMut(&[f32])>(&mut self, report: &[u8], mut sink: F) -> MicDecodeStats {
            if !self.initialized || report.len() < MIC_REPORT_MIN_LEN {
                return MicDecodeStats::default();
            }
            let is_mic = unsafe { ds5_is_mic_report(report.as_ptr(), report.len()) };
            if !is_mic {
                return MicDecodeStats::default();
            }
            let mut context = SinkContext { sink: &mut sink };
            let result = unsafe {
                ds5_mic_decoder_push(
                    &mut self.decoder,
                    report.as_ptr(),
                    report.len(),
                    mic_pcm_trampoline::<F>,
                    &mut context as *mut SinkContext<'_, F> as *mut c_void,
                )
            };
            MicDecodeStats {
                received: result.received,
                concealed: result.concealed,
                reset: result.reset,
            }
        }
    }

    impl Drop for MicDecoder {
        fn drop(&mut self) {
            if self.initialized {
                unsafe { ds5_mic_decoder_free(&mut self.decoder) };
                self.initialized = false;
            }
        }
    }

    /// Safe owner of the speaker Opus encoder (`ds5_speaker_encoder_create`): 48 kHz mono,
    /// 24.8 kb/s CBR, 10 ms expert frame duration, two 31-byte frames per report.
    pub struct SpeakerEncoder {
        encoder: *mut c_void,
    }

    // The OpusEncoder pointer is owned exclusively by this value.
    unsafe impl Send for SpeakerEncoder {}

    impl SpeakerEncoder {
        /// Frames consumed by one encoded report (two 480-sample Opus frames after 512→480 compression).
        pub const FRAMES_PER_REPORT: usize = SPEAKER_FRAMES_PER_REPORT;
        /// Encoded bytes per report (two 31-byte frames).
        pub const REPORT_BYTES: usize = SPEAKER_FRAME_BYTES;

        /// Create the fixed-configuration speaker encoder.
        pub fn new() -> Result<Self, String> {
            let encoder = unsafe { ds5_speaker_encoder_create() };
            if encoder.is_null() {
                Err("Opus 扬声器编码器初始化失败".to_string())
            } else {
                Ok(Self { encoder })
            }
        }

        /// Reset Opus encoder state (`OPUS_RESET_STATE`).
        pub fn reset(&mut self) {
            if !self.encoder.is_null() {
                unsafe { ds5_speaker_encoder_reset(self.encoder) };
            }
        }

        /// Encode the first 1024 samples of `pcm` into `[frame1 | frame2]` (62 bytes). Returns
        /// `None` when fewer than 1024 samples are given. A frame that fails to encode is
        /// zero-filled by `ds5_speaker_encode_report`; the report is still returned.
        pub fn encode_report(&mut self, pcm: &[f32]) -> Option<[u8; SPEAKER_FRAME_BYTES]> {
            if self.encoder.is_null() || pcm.len() < SPEAKER_FRAMES_PER_REPORT {
                return None;
            }
            let mut frame1 = [0u8; SPEAKER_OPUS_BYTES];
            let mut frame2 = [0u8; SPEAKER_OPUS_BYTES];
            let ok = unsafe {
                ds5_speaker_encode_report(
                    self.encoder,
                    pcm.as_ptr(),
                    frame1.as_mut_ptr(),
                    frame2.as_mut_ptr(),
                )
            };
            let _ = ok;
            let mut out = [0u8; SPEAKER_FRAME_BYTES];
            out[..SPEAKER_OPUS_BYTES].copy_from_slice(&frame1);
            out[SPEAKER_OPUS_BYTES..].copy_from_slice(&frame2);
            Some(out)
        }

        /// Encode an exact 1024-frame report; zero-filled frames on encoder failure.
        pub fn encode_report_1024(
            &mut self,
            pcm: &[f32; SPEAKER_FRAMES_PER_REPORT],
        ) -> [u8; SPEAKER_FRAME_BYTES] {
            self.encode_report(pcm.as_slice())
                .unwrap_or([0u8; SPEAKER_FRAME_BYTES])
        }
    }

    impl Drop for SpeakerEncoder {
        fn drop(&mut self) {
            if !self.encoder.is_null() {
                unsafe { opus_encoder_destroy(self.encoder) };
                self.encoder = ptr::null_mut();
            }
        }
    }

    // MARK: - Shared state

    #[derive(Default)]
    struct Region {
        app: usize,
        mem: usize,
        len: usize,
    }

    struct MicState {
        decoder: Option<MicDecoder>,
        scratch: Vec<f32>,
        arrivals: MicArrivals,
    }

    /// How evenly one session's microphone reports arrived. The controller sends one every
    /// 10 ms; the plug-in's buffer has to cover the longest wait. Logged when the session ends.
    #[derive(Default)]
    struct MicArrivals {
        first: Option<Instant>,
        last: Option<Instant>,
        /// Decoded and concealed audio written, in 48 kHz frames.
        frames: u64,
        /// Least and most the stream has been behind real time, in milliseconds: time since
        /// the first report minus audio written. Their difference is the buffer depth a
        /// reader needs to play the session without a gap.
        behind: Option<(f64, f64)>,
        reports: u32,
        concealed: u32,
        resets: u32,
        longest: Duration,
        over_30_ms: u32,
        over_60_ms: u32,
    }

    impl MicArrivals {
        fn note(&mut self, now: Instant, stats: MicDecodeStats, frames: usize) {
            let first = *self.first.get_or_insert(now);
            self.frames += frames as u64;
            let behind = now.saturating_duration_since(first).as_secs_f64() * 1000.0 - self.frames as f64 / 48.0;
            self.behind = Some(match self.behind {
                Some((least, most)) => (least.min(behind), most.max(behind)),
                None => (behind, behind),
            });
            if let Some(last) = self.last {
                let wait = now.saturating_duration_since(last);
                self.longest = self.longest.max(wait);
                self.over_30_ms += u32::from(wait > Duration::from_millis(30));
                self.over_60_ms += u32::from(wait > Duration::from_millis(60));
            }
            self.last = Some(now);
            self.reports += 1;
            self.concealed += stats.concealed;
            self.resets += u32::from(stats.reset);
        }

        fn log(&self) {
            if self.reports == 0 {
                return;
            }
            // Audio written against the time it took to arrive: a stream that delivers less
            // than real time drains the plug-in's buffer however deep it is.
            let span = match (self.first, self.last) {
                (Some(first), Some(last)) => last.saturating_duration_since(first),
                _ => Duration::ZERO,
            };
            tracing::info!(
                reports = self.reports,
                audio_ms = self.frames / 48,
                span_ms = span.as_millis() as u64,
                jitter_ms = self.behind.map_or(0.0, |(least, most)| most - least).round() as u64,
                concealed = self.concealed,
                resets = self.resets,
                longest_wait_ms = self.longest.as_millis() as u64,
                waits_over_30_ms = self.over_30_ms,
                waits_over_60_ms = self.over_60_ms,
                "microphone session ended"
            );
        }
    }

    struct SpeakerStream {
        encoder: Option<SpeakerEncoder>,
        primed: bool,
    }

    #[derive(Default)]
    struct LeaseState {
        received: bool,
        mic: bool,
        speaker: bool,
    }

    #[derive(Default)]
    struct DesiredState {
        presence: bool,
        link_fast: bool,
    }

    #[derive(Default)]
    struct ManagerState {
        disconnected: bool,
    }

    struct Inner {
        stopped: AtomicBool,
        connected: AtomicBool,
        /// Between `mic_begin` and `mic_end`. Microphone reports outside a session are dropped.
        mic_live: AtomicBool,
        generation: AtomicU64,
        helper_build: Mutex<Option<String>>,
        region: Mutex<Region>,
        mic: Mutex<MicState>,
        speaker: Mutex<SpeakerStream>,
        lease_state: Mutex<LeaseState>,
        desired: Mutex<DesiredState>,
        callbacks: Mutex<Callbacks>,
        conn: Mutex<Option<usize>>,
        manager_state: Mutex<ManagerState>,
        wake: Condvar,
    }

    impl Inner {
        fn new() -> Self {
            let decoder = match MicDecoder::new() {
                Ok(decoder) => Some(decoder),
                Err(_) => None,
            };
            let encoder = match SpeakerEncoder::new() {
                Ok(encoder) => Some(encoder),
                Err(_) => None,
            };
            Self {
                stopped: AtomicBool::new(false),
                connected: AtomicBool::new(false),
                mic_live: AtomicBool::new(false),
                generation: AtomicU64::new(0),
                helper_build: Mutex::new(None),
                region: Mutex::new(Region::default()),
                mic: Mutex::new(MicState {
                    decoder,
                    scratch: Vec::new(),
                    arrivals: MicArrivals::default(),
                }),
                speaker: Mutex::new(SpeakerStream {
                    encoder,
                    primed: false,
                }),
                lease_state: Mutex::new(LeaseState::default()),
                desired: Mutex::new(DesiredState::default()),
                callbacks: Mutex::new(Callbacks::default()),
                conn: Mutex::new(None),
                manager_state: Mutex::new(ManagerState::default()),
                wake: Condvar::new(),
            }
        }

        fn emit_lease(&self, mic: bool, speaker: bool) {
            if self.stopped.load(Ordering::SeqCst) {
                return;
            }
            let callback = self.callbacks.lock().lease.clone();
            if let Some(callback) = callback {
                let _ = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                    callback(mic, speaker);
                }));
            }
        }

        fn emit_connection(&self, connected: bool) {
            if self.stopped.load(Ordering::SeqCst) {
                return;
            }
            let callback = self.callbacks.lock().connection.clone();
            if let Some(callback) = callback {
                let _ = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                    callback(connected);
                }));
            }
        }

        fn emit_voice_pcm(&self, pcm: &[f32]) {
            if pcm.is_empty() || self.stopped.load(Ordering::SeqCst) {
                return;
            }
            let callback = self.callbacks.lock().voice_pcm.clone();
            if let Some(callback) = callback {
                let _ = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                    callback(pcm);
                }));
            }
        }

        fn handle_xpc_event(&self, event: *mut c_void, generation: u64) {
            if event.is_null() || generation != self.generation.load(Ordering::SeqCst) {
                return;
            }
            if is_xpc_dictionary(event) {
                let op_ptr = unsafe { xpc_dictionary_get_string(event, K_OP.as_ptr()) };
                if op_ptr.is_null() {
                    return;
                }
                let op = unsafe { CStr::from_ptr(op_ptr) }.to_string_lossy();
                if op == OP_LEASE {
                    let mic = unsafe { xpc_dictionary_get_bool(event, K_MIC.as_ptr()) };
                    let speaker = unsafe { xpc_dictionary_get_bool(event, K_SPEAKER.as_ptr()) };
                    let connected = self.connected.load(Ordering::SeqCst);
                    {
                        let mut lease = self.lease_state.lock();
                        lease.received = true;
                        lease.mic = mic;
                        lease.speaker = speaker;
                    }
                    if connected {
                        self.emit_lease(mic, speaker);
                    }
                }
            } else if is_xpc_error(event) {
                {
                    let mut state = self.manager_state.lock();
                    state.disconnected = true;
                }
                self.wake.notify_all();
            }
        }

        fn release_region(region: Region) {
            if region.app != 0 {
                unsafe { ds5_app_detach(region.app as *mut c_void) };
            }
            if region.mem != 0 && region.len != 0 {
                unsafe { munmap(region.mem as *mut c_void, region.len) };
            }
        }

        fn install_region(&self, app: usize, mem: usize, len: usize) {
            let old = {
                let mut region = self.region.lock();
                std::mem::replace(&mut *region, Region { app, mem, len })
            };
            Self::release_region(old);
        }

        fn detach_region(&self) {
            let old = {
                let mut region = self.region.lock();
                std::mem::replace(&mut *region, Region::default())
            };
            Self::release_region(old);
        }

        fn send_message(&self, op: &CStr, fill: impl FnOnce(*mut c_void)) -> bool {
            let slot = self.conn.lock();
            let Some(connection) = *slot else {
                return false;
            };
            unsafe {
                let message = xpc_dictionary_create(ptr::null(), ptr::null(), 0);
                if message.is_null() {
                    return false;
                }
                xpc_dictionary_set_string(message, K_OP.as_ptr(), op.as_ptr());
                fill(message);
                xpc_connection_send_message(connection as *mut c_void, message);
                xpc_release(message);
            }
            true
        }

        fn send_presence_value(&self, connected: bool) {
            let _ = self.send_message(OP_PRESENCE, |message| unsafe {
                xpc_dictionary_set_bool(message, K_CONNECTED.as_ptr(), connected);
            });
        }

        fn send_link_value(&self, fast: bool) {
            let _ = self.send_message(OP_LINK, |message| unsafe {
                xpc_dictionary_set_bool(message, K_FAST.as_ptr(), fast);
            });
        }

        fn send_capture_value(&self, state: &str) {
            let clean = state.replace('\0', " ");
            let _ = self.send_message(OP_CAPTURE, |message| {
                if let Ok(value) = CString::new(clean) {
                    unsafe {
                        xpc_dictionary_set_string(message, K_STATE.as_ptr(), value.as_ptr());
                    }
                }
            });
        }

        fn cleanup_connection(&self, connection: *mut c_void) {
            {
                let mut slot = self.conn.lock();
                if *slot == Some(connection as usize) {
                    *slot = None;
                }
            }
            if !connection.is_null() {
                unsafe {
                    xpc_connection_cancel(connection);
                    xpc_release(connection);
                }
            }
        }

        fn handle_disconnect(&self) {
            let was_connected = self.connected.swap(false, Ordering::SeqCst);
            let connection = self.conn.lock().take();
            if let Some(connection) = connection {
                unsafe {
                    xpc_connection_cancel(connection as *mut c_void);
                    xpc_release(connection as *mut c_void);
                }
            }
            *self.helper_build.lock() = None;
            // Release the old shared-memory mapping immediately on disconnect; the next hello
            // maps a fresh region from the restarted helper.
            self.detach_region();
            if was_connected {
                self.emit_lease(false, false);
                self.emit_connection(false);
            }
        }

        fn shutdown_cleanup(&self) {
            self.connected.store(false, Ordering::SeqCst);
            let connection = self.conn.lock().take();
            if let Some(connection) = connection {
                unsafe {
                    xpc_connection_cancel(connection as *mut c_void);
                    xpc_release(connection as *mut c_void);
                }
            }
            *self.helper_build.lock() = None;
            self.detach_region();
        }

        fn connect_once(self: &Arc<Self>, queue: *mut c_void, build: &str) -> bool {
            let generation = self
                .generation
                .fetch_add(1, Ordering::SeqCst)
                .wrapping_add(1);
            {
                let mut state = self.manager_state.lock();
                state.disconnected = false;
            }
            {
                let mut lease = self.lease_state.lock();
                *lease = LeaseState::default();
            }

            let service = match CString::new(HELPER_MACH_SERVICE) {
                Ok(service) => service,
                Err(_) => return false,
            };
            let connection = unsafe {
                xpc_connection_create_mach_service(
                    service.as_ptr(),
                    queue,
                    XPC_CONNECTION_MACH_SERVICE_PRIVILEGED,
                )
            };
            if connection.is_null() {
                return false;
            }

            unsafe {
                install_event_handler(connection, self, generation);
                xpc_connection_activate(connection);
            }
            // Publish the connection only after activation: XPC forbids cancelling or releasing an
            // inactive connection, and Drop cancels whatever is published here to interrupt hello.
            {
                let mut slot = self.conn.lock();
                *slot = Some(connection as usize);
            }
            if self.stopped.load(Ordering::SeqCst) || self.manager_state.lock().disconnected {
                self.cleanup_connection(connection);
                return false;
            }

            let hello = build_hello_message(build);
            if hello.is_null() {
                self.cleanup_connection(connection);
                return false;
            }
            let reply = unsafe { xpc_connection_send_message_with_reply_sync(connection, hello) };
            unsafe { xpc_release(hello) };

            let mut attached: Option<(usize, usize, usize)> = None;
            let mut helper_build_value: Option<String> = None;
            let mut reply_ok = false;
            if !reply.is_null() {
                if is_xpc_dictionary(reply) {
                    let status = unsafe { xpc_dictionary_get_int64(reply, K_STATUS.as_ptr()) };
                    let shm = unsafe { xpc_dictionary_get_value(reply, K_SHM.as_ptr()) };
                    helper_build_value = xpc_dictionary_string(reply, K_BUILD);
                    if status == 0 && is_xpc_shmem(shm) {
                        let mut address: *mut c_void = ptr::null_mut();
                        let size = unsafe { xpc_shmem_map(shm, &mut address) };
                        if !address.is_null() && size > 0 {
                            let app = unsafe { ds5_app_attach(address, size) };
                            if !app.is_null() {
                                attached = Some((app as usize, address as usize, size));
                                reply_ok = true;
                            } else {
                                unsafe { munmap(address, size) };
                            }
                        }
                    }
                }
                unsafe { xpc_release(reply) };
            }

            if !reply_ok {
                if let Some((app, memory, size)) = attached {
                    unsafe {
                        ds5_app_detach(app as *mut c_void);
                        munmap(memory as *mut c_void, size);
                    }
                }
                self.cleanup_connection(connection);
                return false;
            }

            let stopped = self.stopped.load(Ordering::SeqCst);
            let disconnected = self.manager_state.lock().disconnected;
            if stopped || disconnected {
                if let Some((app, memory, size)) = attached {
                    unsafe {
                        ds5_app_detach(app as *mut c_void);
                        munmap(memory as *mut c_void, size);
                    }
                }
                self.cleanup_connection(connection);
                return false;
            }

            let Some((app, memory, size)) = attached else {
                self.cleanup_connection(connection);
                return false;
            };
            self.install_region(app, memory, size);
            *self.helper_build.lock() = helper_build_value;
            self.connected.store(true, Ordering::SeqCst);

            self.emit_connection(true);

            // A restarted helper knows nothing: replay the App's presence and link rhythm.
            let (presence, link_fast) = {
                let desired = self.desired.lock();
                (desired.presence, desired.link_fast)
            };
            self.send_presence_value(presence);
            if link_fast {
                self.send_link_value(true);
            }

            // A lease may have arrived before the hello reply (the helper sends it before replying).
            let pending = {
                let lease = self.lease_state.lock();
                if lease.received {
                    Some((lease.mic, lease.speaker))
                } else {
                    None
                }
            };
            if let Some((mic, speaker)) = pending {
                self.emit_lease(mic, speaker);
            }
            true
        }
    }

    fn xpc_dictionary_string(dict: *mut c_void, key: &CStr) -> Option<String> {
        let pointer = unsafe { xpc_dictionary_get_string(dict, key.as_ptr()) };
        if pointer.is_null() {
            None
        } else {
            let text = unsafe { CStr::from_ptr(pointer) }
                .to_string_lossy()
                .into_owned();
            if text.is_empty() {
                None
            } else {
                Some(text)
            }
        }
    }

    fn build_hello_message(build: &str) -> *mut c_void {
        let clean = build.replace('\0', " ");
        let build_c = match CString::new(clean) {
            Ok(value) => value,
            Err(_) => return ptr::null_mut(),
        };
        unsafe {
            let message = xpc_dictionary_create(ptr::null(), ptr::null(), 0);
            if message.is_null() {
                return message;
            }
            xpc_dictionary_set_string(message, K_OP.as_ptr(), OP_HELLO.as_ptr());
            xpc_dictionary_set_string(message, K_BUILD.as_ptr(), build_c.as_ptr());
            message
        }
    }

    fn wait_retry(inner: &Inner, delay: Duration) -> bool {
        let deadline = Instant::now() + delay;
        let mut state = inner.manager_state.lock();
        loop {
            if inner.stopped.load(Ordering::SeqCst) {
                return false;
            }
            let now = Instant::now();
            if now >= deadline {
                return true;
            }
            let _ = inner.wake.wait_for(&mut state, deadline - now);
        }
    }

    fn manager_loop(inner: Arc<Inner>, queue: *mut c_void, build: String) {
        let mut first_attempt = true;
        while !inner.stopped.load(Ordering::SeqCst) {
            if !first_attempt {
                if !wait_retry(&inner, RECONNECT_DELAY) {
                    break;
                }
            }
            first_attempt = false;
            if inner.stopped.load(Ordering::SeqCst) {
                break;
            }
            let connected = inner.connect_once(queue, &build);
            if connected {
                let mut state = inner.manager_state.lock();
                while !state.disconnected && !inner.stopped.load(Ordering::SeqCst) {
                    let _ = inner.wake.wait_for(&mut state, Duration::from_millis(1000));
                }
                drop(state);
                inner.handle_disconnect();
            }
        }
        inner.shutdown_cleanup();
    }

    // MARK: - XpcAudio

    /// App-side bridge to the root helper and the Bluetooth audio rings.
    ///
    /// Construction starts the XPC manager thread immediately; the connection retries in the
    /// background until the helper is installed and running. Drop cancels the connection, joins the
    /// manager thread, detaches the shared region and frees the Opus codec objects.
    pub struct XpcAudio {
        inner: Arc<Inner>,
        queue: usize,
        manager: Mutex<Option<JoinHandle<()>>>,
    }

    impl Default for XpcAudio {
        fn default() -> Self {
            Self::new()
        }
    }

    impl XpcAudio {
        /// Create the bridge and start connecting to `com.hanyd.ds-control.audio`.
        pub fn new() -> Self {
            let inner = Arc::new(Inner::new());
            let queue = unsafe {
                dispatch_queue_create(c"com.hanyd.ds-control.audio.xpc".as_ptr(), ptr::null_mut())
            };
            let queue_address = queue as usize;
            let build = app_build_stamp();
            let thread_inner = Arc::clone(&inner);
            let handle = thread::Builder::new()
                .name("ds-control-xpc-audio".to_string())
                .spawn(move || manager_loop(thread_inner, queue_address as *mut c_void, build))
                .ok();
            Self {
                inner,
                queue: queue_address,
                manager: Mutex::new(handle),
            }
        }

        // MARK: Callbacks

        /// Called with `(mic, speaker)` whenever the helper pushes a lease.
        pub fn set_lease_callback(&self, callback: impl Fn(bool, bool) + Send + Sync + 'static) {
            self.set_lease_callback_arc(Arc::new(callback));
        }

        /// Arc form, convenient when the same callback is shared with other components.
        pub fn set_lease_callback_arc(&self, callback: LeaseCallback) {
            self.inner.callbacks.lock().lease = Some(callback);
            // Replay the helper's latest lease when callbacks are installed after hello.
            if self.is_connected() {
                let snapshot = {
                    let lease = self.inner.lease_state.lock();
                    if lease.received {
                        Some((lease.mic, lease.speaker))
                    } else {
                        None
                    }
                };
                if let Some((mic, speaker)) = snapshot {
                    let callback = self.inner.callbacks.lock().lease.clone();
                    if let Some(callback) = callback {
                        let _ = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                            callback(mic, speaker);
                        }));
                    }
                }
            }
        }

        /// Called with every decoded or forwarded 48 kHz mono microphone block (for `VoiceLoudness`).
        pub fn set_voice_pcm_callback(&self, callback: impl Fn(&[f32]) + Send + Sync + 'static) {
            self.set_voice_pcm_callback_arc(Arc::new(callback));
        }

        /// Arc form of [`XpcAudio::set_voice_pcm_callback`].
        pub fn set_voice_pcm_callback_arc(&self, callback: VoicePcmCallback) {
            self.inner.callbacks.lock().voice_pcm = Some(callback);
        }

        /// Called when the helper connection becomes ready or is lost.
        pub fn set_connection_callback(&self, callback: impl Fn(bool) + Send + Sync + 'static) {
            self.set_connection_callback_arc(Arc::new(callback));
        }

        /// Arc form of [`XpcAudio::set_connection_callback`].
        pub fn set_connection_callback_arc(&self, callback: ConnectionCallback) {
            self.inner.callbacks.lock().connection = Some(callback);
            // Replay readiness if the helper connected before the callback was installed.
            if self.is_connected() {
                let callback = self.inner.callbacks.lock().connection.clone();
                if let Some(callback) = callback {
                    let _ = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                        callback(true);
                    }));
                }
            }
        }

        // MARK: Connection state and App -> helper messages

        /// Whether hello succeeded, the shared region is mapped and the helper connection is alive.
        pub fn is_connected(&self) -> bool {
            self.inner.connected.load(Ordering::SeqCst)
        }

        /// Build stamp reported by the helper in its hello reply, if connected.
        pub fn helper_build(&self) -> Option<String> {
            self.inner.helper_build.lock().clone()
        }

        /// Tell the helper whether this App holds a Bluetooth DualSense (published as plug-in devices).
        pub fn set_presence(&self, connected: bool) {
            self.inner.desired.lock().presence = connected;
            if self.is_connected() {
                self.inner.send_presence_value(connected);
            }
        }

        /// Alias for [`XpcAudio::set_presence`].
        pub fn send_presence(&self, connected: bool) {
            self.set_presence(connected);
        }

        /// Alias for [`XpcAudio::set_presence`].
        pub fn presence(&self, connected: bool) {
            self.set_presence(connected);
        }

        /// Hold (`true`) or release (`false`) the 7.5 ms Bluetooth link rhythm.
        pub fn set_link(&self, fast: bool) {
            let changed = {
                let mut desired = self.inner.desired.lock();
                if desired.link_fast == fast {
                    false
                } else {
                    desired.link_fast = fast;
                    true
                }
            };
            if changed && self.is_connected() {
                self.inner.send_link_value(fast);
            }
        }

        /// Alias for [`XpcAudio::set_link`].
        pub fn send_link(&self, fast: bool) {
            self.set_link(fast);
        }

        /// Alias for [`XpcAudio::set_link`].
        pub fn link(&self, fast: bool) {
            self.set_link(fast);
        }

        /// Report a capture state to the helper's log (no reply).
        pub fn capture(&self, state: &str) {
            if self.is_connected() {
                self.inner.send_capture_value(state);
            }
        }

        /// Alias for [`XpcAudio::capture`].
        pub fn send_capture(&self, state: &str) {
            self.capture(state);
        }

        /// Alias for [`XpcAudio::capture`].
        pub fn report_capture(&self, state: &str) {
            self.capture(state);
        }

        // MARK: Microphone path

        /// Start a shared-region mic session and reset the Opus decoder. Returns the session start
        /// timestamp (`CLOCK_MONOTONIC_RAW` ns) to compare with [`XpcAudio::mic_pulled`], or 0 when
        /// the helper is not connected.
        ///
        /// Call it before telling the controller to open its microphone: frames that arrive
        /// before the session exists are dropped.
        pub fn mic_begin(&self) -> u64 {
            let region = self.inner.region.lock();
            {
                let mut mic = self.inner.mic.lock();
                if let Some(decoder) = mic.decoder.as_mut() {
                    decoder.reset();
                }
                mic.arrivals = MicArrivals::default();
            }
            self.inner.mic_live.store(true, Ordering::Release);
            if region.app == 0 {
                0
            } else {
                unsafe { ds5_app_mic_begin(region.app as *mut c_void) }
            }
        }

        /// End the mic session: later microphone reports are dropped, and audio still queued
        /// for the plug-in is discarded so the next client to record cannot receive it.
        pub fn mic_end(&self) {
            // Under the region lock, so a report being decoded finishes before the mark.
            let region = self.inner.region.lock();
            if self.inner.mic_live.swap(false, Ordering::AcqRel) {
                std::mem::take(&mut self.inner.mic.lock().arrivals).log();
            }
            if region.app != 0 {
                unsafe { ds5_app_mic_end(region.app as *mut c_void) };
            }
        }

        /// When the HAL plug-in last delivered microphone audio of this session to a client.
        pub fn mic_pulled(&self) -> u64 {
            let region = self.inner.region.lock();
            if region.app == 0 {
                0
            } else {
                unsafe { ds5_app_mic_pulled(region.app as *mut c_void) }
            }
        }

        /// Whether the Opus microphone decoder was created successfully.
        pub fn mic_decoder_ready(&self) -> bool {
            self.inner.mic.lock().decoder.is_some()
        }

        /// Decode one Bluetooth microphone input report on the calling (HID) thread: writes every
        /// decoded/concealed block to the shared mic ring and hands the PCM to the voice callback.
        ///
        /// Reports that are not mic frames, or calls while the helper is disconnected, return
        /// zeroed stats. The voice callback is invoked outside all internal locks.
        pub fn handle_mic_report(&self, report: &[u8]) -> MicDecodeStats {
            if report.len() < MIC_REPORT_MIN_LEN {
                return MicDecodeStats::default();
            }
            let is_mic = unsafe { ds5_is_mic_report(report.as_ptr(), report.len()) };
            if !is_mic {
                return MicDecodeStats::default();
            }

            let region = self.inner.region.lock();
            // The controller keeps sending for a moment after it is told to stop, and may
            // never have received the command. None of that belongs to a session.
            if !self.inner.mic_live.load(Ordering::Acquire) {
                return MicDecodeStats::default();
            }
            let app = region.app;
            let mut mic = self.inner.mic.lock();
            let stats;
            {
                let MicState { decoder, scratch, .. } = &mut *mic;
                let Some(decoder) = decoder.as_mut() else {
                    return MicDecodeStats::default();
                };
                scratch.clear();
                if app != 0 {
                    let app_pointer = app as *mut c_void;
                    let output = &mut *scratch;
                    stats = decoder.push(report, |pcm| {
                        unsafe {
                            ds5_app_mic_write(app_pointer, pcm.as_ptr(), pcm.len() as u32);
                        }
                        output.extend_from_slice(pcm);
                    });
                } else {
                    let output = &mut *scratch;
                    stats = decoder.push(report, |pcm| {
                        output.extend_from_slice(pcm);
                    });
                }
            }
            let frames = mic.scratch.len();
            mic.arrivals.note(Instant::now(), stats, frames);
            let pcm = std::mem::take(&mut mic.scratch);
            drop(mic);
            drop(region);

            if !pcm.is_empty() {
                self.inner.emit_voice_pcm(&pcm);
                let mut mic = self.inner.mic.lock();
                if mic.scratch.is_empty() && mic.scratch.capacity() < pcm.capacity() {
                    mic.scratch = pcm;
                }
            }
            stats
        }

        /// Alias for [`XpcAudio::handle_mic_report`].
        pub fn push_mic_report(&self, report: &[u8]) -> MicDecodeStats {
            self.handle_mic_report(report)
        }

        /// Write already-decoded 48 kHz mono PCM (e.g. forwarded from another Mac) into the shared
        /// mic ring and hand it to the voice callback.
        pub fn mic_write_pcm(&self, pcm: &[f32]) {
            if pcm.is_empty() {
                return;
            }
            {
                let region = self.inner.region.lock();
                if region.app != 0 {
                    let frames = pcm.len().min(u32::MAX as usize) as u32;
                    unsafe {
                        ds5_app_mic_write(region.app as *mut c_void, pcm.as_ptr(), frames);
                    }
                }
            }
            self.inner.emit_voice_pcm(pcm);
        }

        // MARK: Speaker path

        /// Begin a speaker playback run: reset encoder state and priming, skip old queued audio.
        pub fn speaker_begin(&self) {
            let region = self.inner.region.lock();
            let mut speaker = self.inner.speaker.lock();
            if let Some(encoder) = speaker.encoder.as_mut() {
                encoder.reset();
            }
            speaker.primed = false;
            if region.app != 0 {
                unsafe { ds5_app_speaker_skip(region.app as *mut c_void) };
            }
        }

        /// Drop everything currently queued in the shared speaker ring.
        pub fn speaker_skip(&self) {
            let region = self.inner.region.lock();
            if region.app != 0 {
                unsafe { ds5_app_speaker_skip(region.app as *mut c_void) };
            }
        }

        /// Frames currently queued in the shared speaker ring.
        pub fn speaker_available(&self) -> u32 {
            let region = self.inner.region.lock();
            if region.app == 0 {
                0
            } else {
                unsafe { ds5_app_speaker_available(region.app as *mut c_void) }
            }
        }

        /// Read up to `out.len()` mono frames from the speaker ring; returns frames read.
        pub fn speaker_read(&self, out: &mut [f32]) -> u32 {
            if out.is_empty() {
                return 0;
            }
            let region = self.inner.region.lock();
            if region.app == 0 {
                return 0;
            }
            let frames = out.len().min(u32::MAX as usize) as u32;
            unsafe { ds5_app_speaker_read(region.app as *mut c_void, out.as_mut_ptr(), frames) }
        }

        /// Whether the Opus speaker encoder was created successfully.
        pub fn speaker_encoder_ready(&self) -> bool {
            self.inner.speaker.lock().encoder.is_some()
        }

        /// One sender tick: apply `ds5_speaker_tick_decide` (2048-frame priming), read up to 1024
        /// frames from the speaker ring, zero-fill any shortfall and encode two 31-byte Opus frames.
        ///
        /// Returns `None` while priming (or when there is no encoder/region), and `Some(62 bytes)`
        /// on ticks that should be handed to `BluetoothComposer::next` as its speaker frames. A
        /// primed underrun still returns a report (zero-filled shortfall) and re-primes afterwards,
        /// matching upstream `BluetoothSpeaker`.
        pub fn next_speaker_report(&self) -> Option<[u8; SPEAKER_FRAME_BYTES]> {
            let region = self.inner.region.lock();
            if region.app == 0 {
                return None;
            }
            let app = region.app as *mut c_void;
            let available = unsafe { ds5_app_speaker_available(app) };
            let mut speaker = self.inner.speaker.lock();
            if speaker.encoder.is_none() {
                return None;
            }
            let tick = unsafe { ds5_speaker_tick_decide(speaker.primed, available) };
            speaker.primed = tick.primed;
            if !tick.play {
                return None;
            }
            let frames_to_read = (tick.read as usize).min(SPEAKER_FRAMES_PER_REPORT);
            let mut pcm = [0.0f32; SPEAKER_FRAMES_PER_REPORT];
            if frames_to_read > 0 {
                let _ =
                    unsafe { ds5_app_speaker_read(app, pcm.as_mut_ptr(), frames_to_read as u32) };
            }
            speaker.encoder.as_mut()?.encode_report(&pcm)
        }

        /// Encode a caller-provided 1024-frame block (e.g. the App's own clip) with the same
        /// encoder, without touching the speaker ring or priming state.
        pub fn encode_speaker_pcm(&self, pcm: &[f32]) -> Option<[u8; SPEAKER_FRAME_BYTES]> {
            self.inner
                .speaker
                .lock()
                .encoder
                .as_mut()?
                .encode_report(pcm)
        }

        // MARK: Driver status / install

        /// Read-only self-check for the driver UI and diagnostics.
        pub fn check_driver_status(&self) -> DriverStatusInfo {
            let helper_installed = path_present(Path::new(HELPER_PATH));
            let hal_plugin_installed = path_present(Path::new(HAL_PLUGIN_PATH));
            let mut legacy_details = Vec::new();
            for (path, label) in LEGACY_ENTRIES {
                if path_present(Path::new(path)) {
                    legacy_details.push(format!("{label}: {path}"));
                }
            }
            DriverStatusInfo {
                helper_installed,
                helper_connected: self.is_connected(),
                hal_plugin_installed,
                legacy_driver_detected: !legacy_details.is_empty(),
                legacy_details,
            }
        }

        /// Ask for an administrator password once and run the bundled `ds-audiod` to install or
        /// repair the driver (`--install` on a fresh system, `--reinstall` when a helper or HAL
        /// plug-in is already present). Blocks until `osascript` finishes; call off the UI thread.
        pub fn install_driver_elevated() -> Result<String, String> {
            let helper = locate_helper_binary().ok_or_else(|| {
                "未找到 ds-audiod 可执行文件（发布版仅使用当前 App 包内 Contents/MacOS/ds-audiod）"
                    .to_string()
            })?;
            let app = locate_app_bundle()
                .ok_or_else(|| "未找到当前运行所属的 DS Control.app 应用包".to_string())?;
            let helper_text = safe_path_text(&helper, "ds-audiod 可执行文件")?;
            let app_text = safe_path_text(&app, "DS Control.app 应用包")?;
            let flag = install_mode_flag(
                path_present(Path::new(HELPER_PATH)),
                path_present(Path::new(HAL_PLUGIN_PATH)),
            );
            let command = format!(
                "{} {} {}",
                shell_single_quote(&helper_text),
                flag,
                shell_single_quote(&app_text)
            );
            run_elevated_shell(&command, "蓝牙音频驱动安装完成")
        }

        /// Ask for an administrator password once and run `ds-audiod --clean-legacy`.
        /// Blocks until `osascript` finishes; call off the UI thread.
        pub fn clean_legacy_driver_elevated() -> Result<String, String> {
            let helper = locate_helper_binary()
                .ok_or_else(|| "未找到 ds-audiod 可执行文件，无法清理旧版驱动".to_string())?;
            let helper_text = safe_path_text(&helper, "ds-audiod 可执行文件")?;
            let command = format!("{} --clean-legacy", shell_single_quote(&helper_text));
            run_elevated_shell(&command, "旧版蓝牙音频驱动残留已清理")
        }
    }

    impl Drop for XpcAudio {
        fn drop(&mut self) {
            {
                let _state = self.inner.manager_state.lock();
                self.inner.stopped.store(true, Ordering::SeqCst);
            }
            self.inner.wake.notify_all();
            // Interrupt a synchronous hello if one is in flight.
            {
                let slot = self.inner.conn.lock();
                if let Some(connection) = *slot {
                    unsafe { xpc_connection_cancel(connection as *mut c_void) };
                }
            }
            let handle = self.manager.lock().take();
            if let Some(handle) = handle {
                let _ = handle.join();
            }
            self.inner.shutdown_cleanup();
            if self.queue != 0 {
                unsafe { dispatch_release(self.queue as *mut c_void) };
            }
        }
    }

    /// Module-level convenience wrapper for [`XpcAudio::install_driver_elevated`].
    pub fn install_driver_elevated() -> Result<String, String> {
        XpcAudio::install_driver_elevated()
    }

    /// Module-level convenience wrapper for [`XpcAudio::clean_legacy_driver_elevated`].
    pub fn clean_legacy_driver_elevated() -> Result<String, String> {
        XpcAudio::clean_legacy_driver_elevated()
    }

    /// Alias for [`XpcAudio`].
    pub type XpcAudioClient = XpcAudio;
    /// Alias for [`XpcAudio`].
    pub type AudioXpc = XpcAudio;

    // MARK: - Driver status helpers

    /// Result of the Bluetooth audio driver self-check (`check_driver_status`).
    #[derive(Debug, Clone, Default, PartialEq, Eq)]
    pub struct DriverStatusInfo {
        pub helper_installed: bool,
        pub helper_connected: bool,
        pub hal_plugin_installed: bool,
        pub legacy_driver_detected: bool,
        pub legacy_details: Vec<String>,
    }

    /// Files left behind by upstream DS Control or the earlier experimental driver. Kept aligned
    /// with `crates/ds-audiod`'s `remove_legacy_kit`.
    const LEGACY_ENTRIES: &[(&str, &str)] = &[
        (
            "/Library/LaunchDaemons/com.lunar13737.ds-control.audio.plist",
            "旧版 launchd 服务 com.lunar13737.ds-control.audio",
        ),
        (
            "/Library/PrivilegedHelperTools/com.lunar13737.ds-control.audiod",
            "旧版特权 helper com.lunar13737.ds-control.audiod",
        ),
        (
            "/Library/PrivilegedHelperTools/com.lunar13737.ds-control.audiod.new",
            "旧版 helper 临时文件",
        ),
        (
            "/Library/Audio/Plug-Ins/HAL/DSControlAudio.driver",
            "旧版 HAL 驱动 DSControlAudio.driver",
        ),
        (
            "/Library/LaunchDaemons/com.psgrok.DualSenseAudio.helper.plist",
            "实验版 launchd 服务 com.psgrok.DualSenseAudio.helper",
        ),
        (
            "/Library/Audio/Plug-Ins/HAL/DualSenseAudio.driver",
            "实验版 HAL 驱动 DualSenseAudio.driver",
        ),
        (
            "/Library/Application Support/DualSenseAudio",
            "实验版 DualSenseAudio 数据目录",
        ),
    ];

    fn path_present(path: &Path) -> bool {
        std::fs::symlink_metadata(path).is_ok()
    }

    fn is_executable_file(path: &Path) -> bool {
        match std::fs::metadata(path) {
            Ok(metadata) => metadata.is_file() && (metadata.permissions().mode() & 0o111) != 0,
            Err(_) => false,
        }
    }

    /// `--reinstall` when a helper or HAL plug-in already exists (repair/update path); a fresh
    /// install otherwise.
    fn install_mode_flag(helper_present: bool, plugin_present: bool) -> &'static str {
        if helper_present || plugin_present {
            "--reinstall"
        } else {
            "--install"
        }
    }

    /// Reject paths containing control characters (NUL, newline, CR, tabs, …) or invalid UTF-8
    /// before they can reach the privileged shell/AppleScript command.
    fn path_is_safe(path: &Path) -> bool {
        match path.to_str() {
            Some(text) => !text.is_empty() && !text.chars().any(|ch| ch.is_control()),
            None => false,
        }
    }

    fn safe_path_text(path: &Path, what: &str) -> Result<String, String> {
        match path.to_str() {
            Some(text) if !text.is_empty() && !text.chars().any(|ch| ch.is_control()) => {
                Ok(text.to_string())
            }
            _ => Err(format!(
                "{what}路径包含控制字符或不是有效 UTF-8，已拒绝执行提权命令"
            )),
        }
    }

    /// The `.app` bundle that contains the currently running executable (its path must be inside
    /// that bundle's `Contents` directory).
    fn current_exe_app_bundle() -> Option<PathBuf> {
        let exe = std::env::current_exe().ok()?;
        for ancestor in exe.ancestors() {
            if ancestor.extension().and_then(|ext| ext.to_str()) == Some("app") && ancestor.is_dir()
            {
                let contents = ancestor.join("Contents");
                if exe.starts_with(&contents) {
                    return Some(ancestor.to_path_buf());
                }
            }
        }
        None
    }

    fn locate_helper_binary() -> Option<PathBuf> {
        #[cfg(not(debug_assertions))]
        {
            // Release builds only trust the helper embedded in the running .app bundle. Env
            // overrides, the working directory, CARGO_MANIFEST_DIR and an installed helper path
            // are deliberately not consulted here.
            let app = current_exe_app_bundle()?;
            let helper = app.join("Contents/MacOS/ds-audiod");
            if !path_is_safe(&app) || !path_is_safe(&helper) || !is_executable_file(&helper) {
                return None;
            }
            Some(helper)
        }
        #[cfg(debug_assertions)]
        {
            if let Ok(raw) = std::env::var("DS_CONTROL_AUDIOD") {
                let path = PathBuf::from(raw);
                if path_is_safe(&path) && is_executable_file(&path) {
                    return Some(path);
                }
            }
            let mut candidates: Vec<PathBuf> = Vec::new();
            if let Some(app) = current_exe_app_bundle() {
                candidates.push(app.join("Contents/MacOS/ds-audiod"));
            }
            if let Ok(exe) = std::env::current_exe() {
                if let Some(directory) = exe.parent() {
                    candidates.push(directory.join("ds-audiod"));
                }
            }
            if let Ok(cwd) = std::env::current_dir() {
                candidates.push(cwd.join("target/release/ds-audiod"));
                candidates.push(cwd.join("target/debug/ds-audiod"));
                candidates.push(cwd.join("dist/DS Control.app/Contents/MacOS/ds-audiod"));
            }
            let root = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
                .parent()
                .map(Path::to_path_buf)
                .unwrap_or_default();
            if !root.as_os_str().is_empty() {
                candidates.push(root.join("target/release/ds-audiod"));
                candidates.push(root.join("target/debug/ds-audiod"));
                candidates.push(root.join("dist/DS Control.app/Contents/MacOS/ds-audiod"));
            }
            candidates.push(PathBuf::from(HELPER_PATH));
            candidates
                .into_iter()
                .filter(|path| path_is_safe(path))
                .find(|path| is_executable_file(path))
        }
    }

    fn locate_app_bundle() -> Option<PathBuf> {
        #[cfg(not(debug_assertions))]
        {
            // Release builds use only the .app bundle that contains the running executable.
            current_exe_app_bundle().filter(|path| path_is_safe(path))
        }
        #[cfg(debug_assertions)]
        {
            for variable in ["DS_CONTROL_APP_PATH", "DS_CONTROL_APP"] {
                if let Ok(raw) = std::env::var(variable) {
                    let path = PathBuf::from(raw);
                    if path.is_dir() && path_is_safe(&path) {
                        return Some(path);
                    }
                }
            }
            if let Some(app) = current_exe_app_bundle() {
                if path_is_safe(&app) {
                    return Some(app);
                }
            }
            let mut candidates: Vec<PathBuf> = Vec::new();
            if let Ok(cwd) = std::env::current_dir() {
                candidates.push(cwd.join("dist/DS Control.app"));
            }
            if let Some(root) = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
                .parent()
                .map(Path::to_path_buf)
            {
                candidates.push(root.join("dist/DS Control.app"));
            }
            candidates.push(PathBuf::from("/Applications/DS Control.app"));
            candidates
                .into_iter()
                .find(|path| path.is_dir() && path_is_safe(path))
        }
    }

    /// Single-quote a string for `/bin/sh` (used inside `do shell script`).
    fn shell_single_quote(text: &str) -> String {
        let mut out = String::with_capacity(text.len() + 2);
        out.push('\'');
        for ch in text.chars() {
            if ch == '\'' {
                out.push_str("'\\''");
            } else {
                out.push(ch);
            }
        }
        out.push('\'');
        out
    }

    /// Quote a string for an AppleScript string literal.
    fn applescript_quote(text: &str) -> String {
        let mut out = String::with_capacity(text.len() + 2);
        out.push('"');
        for ch in text.chars() {
            match ch {
                '\\' => out.push_str("\\\\"),
                '"' => out.push_str("\\\""),
                '\n' => out.push_str("\\n"),
                '\r' => out.push_str("\\r"),
                '\t' => out.push_str("\\t"),
                other => out.push(other),
            }
        }
        out.push('"');
        out
    }

    fn run_elevated_shell(command: &str, success_fallback: &str) -> Result<String, String> {
        let script = format!(
            "do shell script {} with administrator privileges",
            applescript_quote(command)
        );
        let output = Command::new("/usr/bin/osascript")
            .arg("-e")
            .arg(&script)
            .output()
            .map_err(|error| format!("无法启动 /usr/bin/osascript：{error}"))?;
        let stdout = String::from_utf8_lossy(&output.stdout).trim().to_string();
        let stderr = String::from_utf8_lossy(&output.stderr).trim().to_string();
        if output.status.success() {
            if stdout.is_empty() {
                Ok(success_fallback.to_string())
            } else {
                Ok(stdout)
            }
        } else {
            let code = output
                .status
                .code()
                .map(|value| value.to_string())
                .unwrap_or_else(|| "?".to_string());
            if !stderr.is_empty() {
                Err(stderr)
            } else if !stdout.is_empty() {
                Err(stdout)
            } else {
                Err(format!("提权命令失败（osascript 退出码 {code}）"))
            }
        }
    }

    /// Read `DSControlBuild` from the enclosing App bundle's `Contents/Info.plist`; `"dev"` when
    /// this executable is not inside a bundle or the key is absent.
    pub fn app_build_stamp() -> String {
        let mut plists: Vec<PathBuf> = Vec::new();
        if let Ok(exe) = std::env::current_exe() {
            for ancestor in exe.ancestors() {
                if ancestor.extension().and_then(|ext| ext.to_str()) == Some("app") {
                    plists.push(ancestor.join("Contents/Info.plist"));
                    break;
                }
            }
            if let Some(macos) = exe.parent() {
                if macos.file_name().and_then(|name| name.to_str()) == Some("MacOS") {
                    if let Some(contents) = macos.parent() {
                        plists.push(contents.join("Info.plist"));
                    }
                }
            }
        }
        for plist in plists {
            if let Some(value) = read_plist_string(&plist, "DSControlBuild") {
                if !value.is_empty() {
                    return value;
                }
            }
        }
        "dev".to_string()
    }

    fn read_plist_string(path: &Path, key: &str) -> Option<String> {
        let bytes = std::fs::read(path).ok()?;
        if bytes.is_empty() || bytes.len() > 16 * 1024 * 1024 {
            return None;
        }
        let key_c = CString::new(key).ok()?;
        unsafe {
            let data = CFDataCreate(ptr::null(), bytes.as_ptr(), bytes.len() as isize);
            if data.is_null() {
                return None;
            }
            let plist = CFPropertyListCreateWithData(
                ptr::null(),
                data,
                K_CF_PROPERTY_LIST_IMMUTABLE,
                ptr::null_mut(),
                ptr::null_mut(),
            );
            CFRelease(data);
            if plist.is_null() {
                return None;
            }
            let mut result: Option<String> = None;
            if CFGetTypeID(plist) == CFDictionaryGetTypeID() {
                let key_string = CFStringCreateWithCString(
                    ptr::null(),
                    key_c.as_ptr(),
                    K_CF_STRING_ENCODING_UTF8,
                );
                if !key_string.is_null() {
                    let value = CFDictionaryGetValue(plist, key_string);
                    CFRelease(key_string);
                    if !value.is_null() && CFGetTypeID(value) == CFStringGetTypeID() {
                        result = cfstring_to_owned(value);
                    }
                }
            }
            CFRelease(plist);
            result
                .map(|text| text.trim().to_string())
                .filter(|text| !text.is_empty())
        }
    }

    fn cfstring_to_owned(value: *const c_void) -> Option<String> {
        unsafe {
            let length = CFStringGetLength(value);
            if length <= 0 {
                return Some(String::new());
            }
            let max_bytes = CFStringGetMaximumSizeForEncoding(length, K_CF_STRING_ENCODING_UTF8);
            if max_bytes <= 0 || max_bytes > (1 << 20) {
                return None;
            }
            let mut buffer = vec![0u8; max_bytes as usize + 1];
            let ok = CFStringGetCString(
                value,
                buffer.as_mut_ptr() as *mut c_char,
                buffer.len() as isize,
                K_CF_STRING_ENCODING_UTF8,
            );
            if ok == 0 {
                return None;
            }
            Some(
                CStr::from_ptr(buffer.as_ptr() as *const c_char)
                    .to_string_lossy()
                    .into_owned(),
            )
        }
    }

    #[cfg(test)]
    mod tests {
        use super::*;

        #[test]
        fn shell_quoting_handles_spaces_and_quotes() {
            assert_eq!(shell_single_quote("/a b/ds-audiod"), "'/a b/ds-audiod'");
            assert_eq!(
                shell_single_quote("/Applications/DS Control.app"),
                "'/Applications/DS Control.app'"
            );
            assert_eq!(shell_single_quote("a'b"), "'a'\\''b'");
            assert_eq!(
                applescript_quote("do 'x' \"y\" \\ z"),
                "\"do 'x' \\\"y\\\" \\\\ z\""
            );
        }

        #[test]
        fn plist_string_parsing_reads_the_build_stamp() {
            let dir = std::env::temp_dir().join(format!(
                "ds-control-xpc-audio-test-xml-{}",
                std::process::id()
            ));
            let _ = std::fs::create_dir_all(&dir);
            let plist = dir.join("Info.plist");
            std::fs::write(
                &plist,
                "<plist><dict><key>CFBundleName</key><string>A</string><key>DSControlBuild</key><string>  20261230194500  </string></dict></plist>",
            )
            .unwrap();
            assert_eq!(
                read_plist_string(&plist, "DSControlBuild").as_deref(),
                Some("20261230194500")
            );
            let _ = std::fs::remove_dir_all(&dir);
        }

        #[test]
        fn plist_string_parsing_handles_binary_plists() {
            // plistlib.dumps({"CFBundleName": "A", "DSControlBuild": "20261230202900"},
            //                fmt=plistlib.FMT_BINARY)
            let hex = "62706c6973743030d2010203045c434642756e646c654e616d655e4453436f6e74726f6c4275696c6451415e3230323631323330323032393030080d1a292b000000000000010100000000000000050000000000000000000000000000003a";
            let mut bytes = Vec::with_capacity(hex.len() / 2);
            let chars: Vec<u8> = hex.bytes().collect();
            for pair in chars.chunks_exact(2) {
                let text = std::str::from_utf8(pair).unwrap();
                bytes.push(u8::from_str_radix(text, 16).unwrap());
            }
            let dir = std::env::temp_dir().join(format!(
                "ds-control-xpc-audio-test-bin-{}",
                std::process::id()
            ));
            let _ = std::fs::create_dir_all(&dir);
            let plist = dir.join("Info.plist");
            std::fs::write(&plist, &bytes).unwrap();
            assert_eq!(
                read_plist_string(&plist, "DSControlBuild").as_deref(),
                Some("20261230202900")
            );
            assert_eq!(read_plist_string(&plist, "MissingKey"), None);
            let _ = std::fs::remove_dir_all(&dir);
        }

        #[test]
        fn install_mode_and_path_validation() {
            assert_eq!(install_mode_flag(false, false), "--install");
            assert_eq!(install_mode_flag(true, false), "--reinstall");
            assert_eq!(install_mode_flag(false, true), "--reinstall");
            assert_eq!(install_mode_flag(true, true), "--reinstall");
            assert!(path_is_safe(Path::new("/Applications/DS Control.app")));
            assert!(!path_is_safe(Path::new("/Applications/DS\nControl.app")));
            assert!(!path_is_safe(Path::new("/Applications/DS\rControl.app")));
            assert!(!path_is_safe(Path::new("/Applications/DS\0Control.app")));
            assert!(safe_path_text(Path::new("/tmp/a\nb"), "测试").is_err());
            assert_eq!(
                safe_path_text(Path::new("/Applications/DS Control.app"), "测试").as_deref(),
                Ok("/Applications/DS Control.app")
            );
        }

        #[cfg(not(debug_assertions))]
        #[test]
        fn release_locators_ignore_env_and_workdir() {
            std::env::set_var("DS_CONTROL_AUDIOD", "/bin/sh");
            std::env::set_var("DS_CONTROL_APP_PATH", "/tmp");
            std::env::set_var("DS_CONTROL_APP", "/tmp");
            let exe = std::env::current_exe().unwrap();
            let inside_app = exe.ancestors().any(|ancestor| {
                ancestor.extension().and_then(|ext| ext.to_str()) == Some("app")
                    && ancestor.is_dir()
                    && exe.starts_with(ancestor.join("Contents"))
            });
            if !inside_app {
                assert!(
                    locate_helper_binary().is_none(),
                    "release must ignore DS_CONTROL_AUDIOD and workdir/target fallbacks"
                );
                assert!(
                    locate_app_bundle().is_none(),
                    "release must ignore DS_CONTROL_APP_PATH and workdir/dist fallbacks"
                );
            }
        }

        #[test]
        fn speaker_geometry_matches_composer() {
            assert_eq!(SPEAKER_FRAME_BYTES, 2 * SPEAKER_OPUS_BYTES);
            assert_eq!(SPEAKER_FRAMES_PER_REPORT, 1024);
            assert_eq!(SPEAKER_PREBUFFER_FRAMES, 2048);
        }
    }
}

#[cfg(target_os = "macos")]
#[allow(unused_imports)]
pub use imp::*;

#[cfg(not(target_os = "macos"))]
mod fallback {
    use std::sync::Arc;

    pub const HELPER_MACH_SERVICE: &str = "com.hanyd.ds-control.audio";
    pub const HELPER_PATH: &str = "/Library/PrivilegedHelperTools/com.hanyd.ds-control.audiod";
    pub const HAL_PLUGIN_PATH: &str = "/Library/Audio/Plug-Ins/HAL/DSControlNextAudio.driver";
    pub const MIC_REPORT_MIN_LEN: usize = 74;
    pub const SPEAKER_FRAMES_PER_REPORT: usize = 1024;
    pub const SPEAKER_OPUS_BYTES: usize = 31;
    pub const SPEAKER_FRAME_BYTES: usize = 62;
    pub const SPEAKER_PREBUFFER_FRAMES: u32 = 2048;

    pub type LeaseCallback = Arc<dyn Fn(bool, bool) + Send + Sync + 'static>;
    pub type VoicePcmCallback = Arc<dyn Fn(&[f32]) + Send + Sync + 'static>;
    pub type ConnectionCallback = Arc<dyn Fn(bool) + Send + Sync + 'static>;

    #[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
    pub struct MicDecodeStats {
        pub received: u32,
        pub concealed: u32,
        pub reset: bool,
    }

    pub struct MicDecoder;

    impl MicDecoder {
        pub fn new() -> Result<Self, String> {
            Err("蓝牙麦克风仅支持 macOS".to_string())
        }

        pub fn reset(&mut self) {}

        pub fn push<F: FnMut(&[f32])>(&mut self, _report: &[u8], _sink: F) -> MicDecodeStats {
            MicDecodeStats::default()
        }
    }

    pub struct SpeakerEncoder;

    impl SpeakerEncoder {
        pub const FRAMES_PER_REPORT: usize = SPEAKER_FRAMES_PER_REPORT;
        pub const REPORT_BYTES: usize = SPEAKER_FRAME_BYTES;

        pub fn new() -> Result<Self, String> {
            Err("蓝牙扬声器仅支持 macOS".to_string())
        }

        pub fn reset(&mut self) {}

        pub fn encode_report(&mut self, _pcm: &[f32]) -> Option<[u8; SPEAKER_FRAME_BYTES]> {
            None
        }

        pub fn encode_report_1024(
            &mut self,
            _pcm: &[f32; SPEAKER_FRAMES_PER_REPORT],
        ) -> [u8; SPEAKER_FRAME_BYTES] {
            [0u8; SPEAKER_FRAME_BYTES]
        }
    }

    #[derive(Debug, Clone, Default, PartialEq, Eq)]
    pub struct DriverStatusInfo {
        pub helper_installed: bool,
        pub helper_connected: bool,
        pub hal_plugin_installed: bool,
        pub legacy_driver_detected: bool,
        pub legacy_details: Vec<String>,
    }

    pub struct XpcAudio;

    impl Default for XpcAudio {
        fn default() -> Self {
            Self::new()
        }
    }

    impl XpcAudio {
        pub fn new() -> Self {
            Self
        }

        pub fn set_lease_callback(&self, _callback: impl Fn(bool, bool) + Send + Sync + 'static) {}

        pub fn set_lease_callback_arc(&self, _callback: LeaseCallback) {}

        pub fn set_voice_pcm_callback(&self, _callback: impl Fn(&[f32]) + Send + Sync + 'static) {}

        pub fn set_voice_pcm_callback_arc(&self, _callback: VoicePcmCallback) {}

        pub fn set_connection_callback(&self, _callback: impl Fn(bool) + Send + Sync + 'static) {}

        pub fn set_connection_callback_arc(&self, _callback: ConnectionCallback) {}

        pub fn is_connected(&self) -> bool {
            false
        }

        pub fn helper_build(&self) -> Option<String> {
            None
        }

        pub fn set_presence(&self, _connected: bool) {}

        pub fn send_presence(&self, connected: bool) {
            self.set_presence(connected);
        }

        pub fn presence(&self, connected: bool) {
            self.set_presence(connected);
        }

        pub fn set_link(&self, _fast: bool) {}

        pub fn send_link(&self, fast: bool) {
            self.set_link(fast);
        }

        pub fn link(&self, fast: bool) {
            self.set_link(fast);
        }

        pub fn capture(&self, _state: &str) {}

        pub fn send_capture(&self, state: &str) {
            self.capture(state);
        }

        pub fn report_capture(&self, state: &str) {
            self.capture(state);
        }

        pub fn mic_begin(&self) -> u64 {
            0
        }

        pub fn mic_end(&self) {}

        pub fn mic_pulled(&self) -> u64 {
            0
        }

        pub fn mic_decoder_ready(&self) -> bool {
            false
        }

        pub fn handle_mic_report(&self, _report: &[u8]) -> MicDecodeStats {
            MicDecodeStats::default()
        }

        pub fn push_mic_report(&self, report: &[u8]) -> MicDecodeStats {
            self.handle_mic_report(report)
        }

        pub fn mic_write_pcm(&self, _pcm: &[f32]) {}

        pub fn speaker_begin(&self) {}

        pub fn speaker_skip(&self) {}

        pub fn speaker_available(&self) -> u32 {
            0
        }

        pub fn speaker_read(&self, _out: &mut [f32]) -> u32 {
            0
        }

        pub fn speaker_encoder_ready(&self) -> bool {
            false
        }

        pub fn next_speaker_report(&self) -> Option<[u8; SPEAKER_FRAME_BYTES]> {
            None
        }

        pub fn encode_speaker_pcm(&self, _pcm: &[f32]) -> Option<[u8; SPEAKER_FRAME_BYTES]> {
            None
        }

        pub fn check_driver_status(&self) -> DriverStatusInfo {
            DriverStatusInfo::default()
        }

        pub fn install_driver_elevated() -> Result<String, String> {
            Err("蓝牙音频驱动仅支持 macOS".to_string())
        }

        pub fn clean_legacy_driver_elevated() -> Result<String, String> {
            Err("旧版驱动清理仅支持 macOS".to_string())
        }
    }

    pub fn app_build_stamp() -> String {
        "dev".to_string()
    }

    pub fn install_driver_elevated() -> Result<String, String> {
        XpcAudio::install_driver_elevated()
    }

    pub fn clean_legacy_driver_elevated() -> Result<String, String> {
        XpcAudio::clean_legacy_driver_elevated()
    }

    pub type XpcAudioClient = XpcAudio;
    pub type AudioXpc = XpcAudio;
}

#[cfg(not(target_os = "macos"))]
#[allow(unused_imports)]
pub use fallback::*;
