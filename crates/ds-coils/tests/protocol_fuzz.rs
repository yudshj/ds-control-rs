//! High-intensity fuzzing / property tests for the `ds-coils` stdin/stdout binary protocol.
//!
//! `ds-coils` is a binary-only crate whose `protocol` module is private, so this integration
//! test includes the exact production source with `#[path]` (no production edits). A custom
//! global allocator records the largest single allocation so malformed length prefixes and
//! sample counts can be proven not to allocate unbounded memory.
//!
//! Default run is a quick smoke profile; `DS_FUZZ_HEAVY=1` (used by `scripts/xrb-fuzz.sh`)
//! runs the multi-hundred-thousand-case multi-threaded stress profile.

#![allow(clippy::all)]

use std::alloc::{GlobalAlloc, Layout, System};
use std::io::{self, ErrorKind, Read};
use std::panic::{catch_unwind, AssertUnwindSafe};
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::Mutex;
use std::time::Instant;

#[path = "../src/protocol.rs"]
mod protocol;

use protocol::*;

// ---------------------------------------------------------------------------------------
// Allocation tracking
// ---------------------------------------------------------------------------------------

struct TrackingAlloc;

static PEAK_ALLOC: AtomicUsize = AtomicUsize::new(0);

fn track_alloc(size: usize) {
    let mut current = PEAK_ALLOC.load(Ordering::Relaxed);
    while size > current {
        match PEAK_ALLOC.compare_exchange_weak(current, size, Ordering::Relaxed, Ordering::Relaxed) {
            Ok(_) => break,
            Err(observed) => current = observed,
        }
    }
}

unsafe impl GlobalAlloc for TrackingAlloc {
    unsafe fn alloc(&self, layout: Layout) -> *mut u8 {
        track_alloc(layout.size());
        System.alloc(layout)
    }

    unsafe fn alloc_zeroed(&self, layout: Layout) -> *mut u8 {
        track_alloc(layout.size());
        System.alloc_zeroed(layout)
    }

    unsafe fn dealloc(&self, ptr: *mut u8, layout: Layout) {
        System.dealloc(ptr, layout)
    }

    unsafe fn realloc(&self, ptr: *mut u8, layout: Layout, new_size: usize) -> *mut u8 {
        track_alloc(new_size);
        System.realloc(ptr, layout, new_size)
    }
}

#[global_allocator]
static GLOBAL_ALLOCATOR: TrackingAlloc = TrackingAlloc;

fn reset_peak_alloc() {
    PEAK_ALLOC.store(0, Ordering::SeqCst);
}

fn peak_alloc() -> usize {
    PEAK_ALLOC.load(Ordering::SeqCst)
}

// ---------------------------------------------------------------------------------------
// Deterministic PRNG / env / failure collection
// ---------------------------------------------------------------------------------------

const GOLDEN: u64 = 0x9E37_79B9_7F4A_7C15;
const DEFAULT_SEED: u64 = 0xC01F_5EED_2026_1212;
const MAX_STORED_FAILURES: usize = 16;

#[derive(Clone)]
struct Rng {
    state: u64,
}

impl Rng {
    fn new(seed: u64) -> Self {
        Self { state: seed }
    }

    #[inline]
    fn next_u64(&mut self) -> u64 {
        self.state = self.state.wrapping_add(GOLDEN);
        let mut z = self.state;
        z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
        z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
        z ^ (z >> 31)
    }

    #[inline]
    fn next_u32(&mut self) -> u32 {
        (self.next_u64() >> 32) as u32
    }

    #[inline]
    fn usize(&mut self, n: usize) -> usize {
        if n == 0 {
            0
        } else {
            (self.next_u64() % n as u64) as usize
        }
    }

    #[inline]
    fn byte(&mut self) -> u8 {
        self.next_u64() as u8
    }
}

fn env_usize(key: &str, default: usize) -> usize {
    std::env::var(key)
        .ok()
        .and_then(|value| value.trim().parse::<usize>().ok())
        .unwrap_or(default)
}

fn env_u64(key: &str, default: u64) -> u64 {
    std::env::var(key)
        .ok()
        .and_then(|value| {
            let value = value.trim();
            if let Some(hex) = value.strip_prefix("0x").or_else(|| value.strip_prefix("0X")) {
                u64::from_str_radix(hex, 16).ok()
            } else {
                value.parse::<u64>().ok()
            }
        })
        .unwrap_or(default)
}

#[derive(Clone, Copy)]
struct FuzzConfig {
    heavy: bool,
    scale: usize,
    threads: usize,
    seed: u64,
}

impl FuzzConfig {
    fn load() -> Self {
        let heavy_var = std::env::var("DS_FUZZ_HEAVY").unwrap_or_default();
        let heavy = matches!(heavy_var.trim().to_ascii_lowercase().as_str(), "1" | "true" | "yes" | "on");
        let scale = env_usize("DS_FUZZ_SCALE", 1).max(1);
        let available = std::thread::available_parallelism().map(|n| n.get()).unwrap_or(8);
        let default_threads = if heavy { available.min(64) } else { available.min(8) };
        let threads = env_usize("DS_FUZZ_THREADS", default_threads).max(1);
        let seed = env_u64("DS_FUZZ_SEED", DEFAULT_SEED);
        Self {
            heavy,
            scale,
            threads,
            seed,
        }
    }

    fn n(&self, heavy: usize, mini: usize) -> usize {
        let base = if self.heavy { heavy } else { mini };
        base.saturating_mul(self.scale)
    }
}

fn partition(total: usize, workers: usize, index: usize) -> usize {
    if workers == 0 {
        return 0;
    }
    total / workers + usize::from(index < total % workers)
}

struct Findings {
    violations: AtomicUsize,
    stored: Mutex<Vec<String>>,
    stop: AtomicBool,
}

impl Findings {
    fn new() -> Self {
        Self {
            violations: AtomicUsize::new(0),
            stored: Mutex::new(Vec::new()),
            stop: AtomicBool::new(false),
        }
    }

    fn fail(&self, message: impl FnOnce() -> String) {
        let slot = self.violations.fetch_add(1, Ordering::Relaxed);
        if slot < MAX_STORED_FAILURES {
            if let Ok(mut stored) = self.stored.lock() {
                stored.push(format!("[protocol_fuzz] {}", message()));
            }
        }
    }

    fn panicked(&self) -> bool {
        self.stop.load(Ordering::Relaxed)
    }
}

fn panic_payload(payload: Box<dyn std::any::Any + Send>) -> String {
    if let Some(text) = payload.downcast_ref::<&str>() {
        (*text).to_string()
    } else if let Some(text) = payload.downcast_ref::<String>() {
        text.clone()
    } else {
        "<non-string panic payload>".to_string()
    }
}

fn hex_snippet(bytes: &[u8]) -> String {
    let shown: Vec<String> = bytes.iter().take(120).map(|b| format!("{b:02x}")).collect();
    if bytes.len() > 120 {
        format!("{}… (len={})", shown.join(""), bytes.len())
    } else {
        format!("{} (len={})", shown.join(""), bytes.len())
    }
}

// ---------------------------------------------------------------------------------------
// Reader / stream helpers
// ---------------------------------------------------------------------------------------

struct CountingReader {
    data: Vec<u8>,
    pos: usize,
    read_calls: usize,
    bytes_returned: usize,
}

impl CountingReader {
    fn new(data: Vec<u8>) -> Self {
        Self {
            data,
            pos: 0,
            read_calls: 0,
            bytes_returned: 0,
        }
    }
}

impl Read for CountingReader {
    fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
        self.read_calls += 1;
        if self.pos >= self.data.len() || buf.is_empty() {
            return Ok(0);
        }
        let n = buf.len().min(self.data.len() - self.pos);
        buf[..n].copy_from_slice(&self.data[self.pos..self.pos + n]);
        self.pos += n;
        self.bytes_returned += n;
        Ok(n)
    }
}

/// Fragmenting reader: returns between `chunk_min` and `chunk_max` bytes per read, optionally
/// interleaving `ErrorKind::Interrupted` every `interrupt_every` reads (which `read_request`
/// must retry).
struct ChunkReader {
    data: Vec<u8>,
    pos: usize,
    chunk_min: usize,
    chunk_max: usize,
    rng_state: u64,
    interrupt_every: usize,
    read_calls: usize,
    interrupts: usize,
    last_interrupted: bool,
}

impl ChunkReader {
    fn new(data: Vec<u8>, chunk_min: usize, chunk_max: usize, interrupt_every: usize, seed: u64) -> Self {
        Self {
            data,
            pos: 0,
            chunk_min: chunk_min.max(1),
            chunk_max: chunk_max.max(chunk_min.max(1)),
            rng_state: seed | 1,
            interrupt_every,
            read_calls: 0,
            interrupts: 0,
            last_interrupted: false,
        }
    }

    fn next_chunk_len(&mut self) -> usize {
        self.rng_state = self
            .rng_state
            .wrapping_mul(6364136223846793005)
            .wrapping_add(1442695040888963407);
        let span = self.chunk_max - self.chunk_min + 1;
        self.chunk_min + ((self.rng_state >> 33) as usize % span)
    }
}

impl Read for ChunkReader {
    fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
        self.read_calls += 1;
        if buf.is_empty() || self.pos >= self.data.len() {
            return Ok(0);
        }
        if self.interrupt_every > 0
            && !self.last_interrupted
            && self.read_calls % self.interrupt_every == 0
            && self.interrupts < self.read_calls / self.interrupt_every
        {
            self.interrupts += 1;
            self.last_interrupted = true;
            return Err(io::Error::new(ErrorKind::Interrupted, "simulated EINTR"));
        }
        self.last_interrupted = false;
        let want = self.next_chunk_len().min(buf.len()).min(self.data.len() - self.pos);
        buf[..want].copy_from_slice(&self.data[self.pos..self.pos + want]);
        self.pos += want;
        Ok(want)
    }
}

fn push_frame(out: &mut Vec<u8>, tag: u8, payload: &[u8]) {
    let length = (1 + payload.len()) as u32;
    out.extend_from_slice(&length.to_le_bytes());
    out.push(tag);
    out.extend_from_slice(payload);
}

fn play_payload(rng: &mut Rng, count: u32) -> Vec<u8> {
    let mut payload = Vec::with_capacity(4 + count as usize * 8);
    payload.extend_from_slice(&count.to_le_bytes());
    for _ in 0..(count as usize * 2) {
        payload.extend_from_slice(&rng.next_u32().to_le_bytes());
    }
    payload
}

fn simple_tag(rng: &mut Rng) -> u8 {
    [TAG_START, TAG_IS_RUNNING, TAG_STOP, TAG_SHUTDOWN][rng.usize(4)]
}

fn random_body_for_parse(rng: &mut Rng) -> Vec<u8> {
    match rng.usize(10) {
        0 | 1 | 2 => {
            // Structured Play with boundary / random sample counts and short payloads.
            let count = [
                0u32,
                1,
                2,
                8,
                u32::MAX,
                0x1FFF_FFFF,
                0x2000_0000,
                0x4000_0000,
                0x7FFF_FFFF,
                0x8000_0000,
                0xFFFF_FFFE,
                rng.next_u32(),
            ][rng.usize(12)];
            let mut body = vec![TAG_PLAY];
            body.extend_from_slice(&count.to_le_bytes());
            let tail_len = match rng.usize(10) {
                0 => 0,
                1 => 3,
                2 => 4,
                3 => 12,
                4 => 20,
                _ => rng.usize(48),
            };
            for _ in 0..tail_len {
                body.push(rng.byte());
            }
            body
        }
        3 => {
            // Valid Play body with small sample_count and exact length.
            let count = rng.usize(9) as u32;
            let mut body = vec![TAG_PLAY];
            body.extend_from_slice(&play_payload(rng, count));
            body
        }
        4 => {
            // Unknown tag with random tail.
            let mut body = vec![[0x00u8, 0x06, 0x7f, 0x80, 0xff][rng.usize(5)]];
            for _ in 0..rng.usize(40) {
                body.push(rng.byte());
            }
            body
        }
        5 => {
            // Simple tag, sometimes with ignored payload.
            let mut body = vec![simple_tag(rng)];
            for _ in 0..rng.usize(12) {
                body.push(rng.byte());
            }
            body
        }
        6 => Vec::new(),
        _ => {
            let len = rng.usize(80);
            (0..len).map(|_| rng.byte()).collect()
        }
    }
}

fn random_safe_stream(rng: &mut Rng) -> Vec<u8> {
    let mut out = Vec::new();
    let segments = 1 + rng.usize(6);
    for _ in 0..segments {
        match rng.usize(100) {
            0..=24 => {
                let tag = simple_tag(rng);
                if rng.usize(5) == 0 {
                    let mut payload = Vec::new();
                    for _ in 0..rng.usize(8) {
                        payload.push(rng.byte());
                    }
                    push_frame(&mut out, tag, &payload);
                } else {
                    push_frame(&mut out, tag, &[]);
                }
            }
            25..=44 => {
                let count = rng.usize(9) as u32;
                let payload = play_payload(rng, count);
                push_frame(&mut out, TAG_PLAY, &payload);
            }
            45..=58 => {
                // Malformed Play payload with huge sample_count but tiny frame.
                let count = [u32::MAX, 0x2000_0000, 0x7FFF_FFFF, 0x8000_0000, rng.next_u32()][rng.usize(5)];
                let mut payload = count.to_le_bytes().to_vec();
                for _ in 0..rng.usize(12) {
                    payload.push(rng.byte());
                }
                push_frame(&mut out, TAG_PLAY, &payload);
            }
            59..=68 => {
                // Unknown tag with small random payload.
                let tag = [0x00u8, 0x06, 0x7f, 0x80, 0xff, rng.byte()][rng.usize(6)];
                let mut payload = Vec::new();
                for _ in 0..rng.usize(16) {
                    payload.push(rng.byte());
                }
                push_frame(&mut out, tag, &payload);
            }
            69..=76 => {
                // Zero-length frame (length prefix 0).
                out.extend_from_slice(&0u32.to_le_bytes());
            }
            77..=86 => {
                // Oversized length prefix rejected before any body allocation.
                let length = [u32::MAX, MAX_FRAME_LEN as u32 + 1, MAX_FRAME_LEN as u32 + 1 + rng.next_u32() % 1000]
                    [rng.usize(3)];
                out.extend_from_slice(&length.to_le_bytes());
            }
            87..=94 => {
                // Truncated header or body: declared length is small and safe.
                if rng.usize(2) == 0 {
                    let bytes = 1 + rng.usize(3);
                    out.extend_from_slice(&(rng.next_u32() & 0xff).to_le_bytes()[..bytes]);
                } else {
                    let declared = 1 + rng.usize(12) as u32;
                    out.extend_from_slice(&declared.to_le_bytes());
                    let supplied = rng.usize(declared as usize);
                    for _ in 0..supplied {
                        out.push(rng.byte());
                    }
                }
            }
            _ => {
                // Small safe frame with random body (tag may be unknown/Play/etc.).
                let payload_len = rng.usize(16);
                let payload: Vec<u8> = (0..payload_len).map(|_| rng.byte()).collect();
                push_frame(&mut out, rng.byte(), &payload);
            }
        }
    }
    out
}

// ---------------------------------------------------------------------------------------
// Targeted boundary tests (run once, before worker threads)
// ---------------------------------------------------------------------------------------

fn expect_err_request(data: Vec<u8>, label: &str, findings: &Findings) -> Option<(usize, usize)> {
    let mut reader = CountingReader::new(data);
    let result = catch_unwind(AssertUnwindSafe(|| read_request(&mut reader)));
    match result {
        Ok(Ok(None)) => {
            findings.fail(|| format!("{label}: expected error, got clean EOF"));
            None
        }
        Ok(Ok(Some(request))) => {
            findings.fail(|| format!("{label}: expected error, got request {request:?}"));
            None
        }
        Ok(Err(_)) => Some((reader.read_calls, reader.bytes_returned)),
        Err(payload) => {
            findings.fail(|| format!("{label}: read_request panicked: {}", panic_payload(payload)));
            None
        }
    }
}

fn targeted_boundaries(findings: &Findings) {
    // 1. Zero-length frame: rejected after exactly the 4-byte header.
    reset_peak_alloc();
    let reads = expect_err_request(0u32.to_le_bytes().to_vec(), "zero length prefix", findings);
    if let Some((calls, bytes)) = reads {
        if calls != 1 || bytes != 4 {
            findings.fail(|| format!("zero-length frame read {calls} calls/{bytes} bytes, expected header only"));
        }
    }
    let peak = peak_alloc();
    println!("[PROTO_FUZZ] boundary zero-length: peak_alloc={peak} bytes");
    if peak > 1 << 20 {
        findings.fail(|| format!("zero-length frame allocated {peak} bytes"));
    }

    // 2. u32::MAX and MAX_FRAME_LEN+1 must be rejected before reading/allocating a body.
    for (label, length) in [
        ("u32::MAX length", u32::MAX),
        ("MAX_FRAME_LEN+1 length", MAX_FRAME_LEN as u32 + 1),
        ("MAX_FRAME_LEN+1000 length", MAX_FRAME_LEN as u32 + 1000),
    ] {
        reset_peak_alloc();
        let reads = expect_err_request(length.to_le_bytes().to_vec(), label, findings);
        if let Some((calls, bytes)) = reads {
            if calls != 1 || bytes != 4 {
                findings.fail(|| format!("{label}: read {calls} calls/{bytes} bytes, expected header only"));
            }
        }
        let peak = peak_alloc();
        println!("[PROTO_FUZZ] boundary {label}: peak_alloc={peak} bytes");
        if peak > 8 << 20 {
            findings.fail(|| format!("{label}: rejected length still allocated {peak} bytes (OOM risk)"));
        }
    }

    // 3. Exact MAX_FRAME_LEN ceiling with a truncated body: must return Err without panic and
    //    allocate at most the documented 256 MiB ceiling (never larger).
    reset_peak_alloc();
    let mut exact_header = (MAX_FRAME_LEN as u32).to_le_bytes().to_vec();
    exact_header.extend_from_slice(&[1, 2, 3]); // truncated body
    let exact_start = Instant::now();
    let exact_reads = expect_err_request(exact_header, "exact MAX_FRAME_LEN truncated", findings);
    let exact_peak = peak_alloc();
    println!(
        "[PROTO_FUZZ] boundary exact MAX_FRAME_LEN={} truncated: peak_alloc={} bytes elapsed={:.3}ms reads={:?}",
        MAX_FRAME_LEN,
        exact_peak,
        exact_start.elapsed().as_secs_f64() * 1000.0,
        exact_reads
    );
    if exact_peak > MAX_FRAME_LEN + (1 << 20) {
        findings.fail(|| format!("exact MAX_FRAME_LEN allocated {exact_peak} bytes > ceiling"));
    }
    if let Some((calls, bytes)) = exact_reads {
        if calls < 2 || bytes != 4 + 3 {
            findings.fail(|| {
                format!("exact MAX_FRAME_LEN truncated read {calls} calls/{bytes} bytes, expected header + 3 body bytes")
            });
        }
    }
    // Also ensure a huge valid length is accepted without panic when the body is empty (EOF).
    let mut eof_header = (MAX_FRAME_LEN as u32).to_le_bytes().to_vec();
    let mut eof_reader = CountingReader::new(std::mem::take(&mut eof_header));
    let eof_result = catch_unwind(AssertUnwindSafe(|| read_request(&mut eof_reader)));
    match eof_result {
        Ok(Err(_)) => {}
        Ok(Ok(None)) => findings.fail(|| "exact MAX_FRAME_LEN with EOF-header returned clean EOF".to_string()),
        Ok(Ok(Some(request))) => findings.fail(|| format!("exact MAX_FRAME_LEN empty body parsed {request:?}")),
        Err(payload) => findings.fail(|| format!("exact MAX_FRAME_LEN empty body panicked: {}", panic_payload(payload))),
    }

    // 4. Malformed sample_count must be rejected before any per-sample allocation.
    let malformed_counts = [
        u32::MAX,
        0xFFFF_FFFE,
        0x8000_0000,
        0x7FFF_FFFF,
        0x4000_0000,
        0x2000_0000,
        0x1FFF_FFFF,
        0x1000_0000,
        1_000_000,
    ];
    reset_peak_alloc();
    for count in malformed_counts {
        let mut body = vec![TAG_PLAY];
        body.extend_from_slice(&count.to_le_bytes());
        body.extend_from_slice(&[0u8; 8]);
        let result = catch_unwind(AssertUnwindSafe(|| parse_request_body(&body)));
        match result {
            Ok(Err(_)) => {}
            Ok(Ok(request)) => {
                findings.fail(|| format!("malformed sample_count {count} unexpectedly parsed as {request:?}"));
            }
            Err(payload) => {
                findings.fail(|| {
                    format!("parse_request_body panicked for sample_count {count}: {}", panic_payload(payload))
                });
            }
        }
    }
    let malformed_peak = peak_alloc();
    println!("[PROTO_FUZZ] malformed sample_count sweep: peak_alloc={malformed_peak} bytes");
    if malformed_peak > 8 << 20 {
        findings.fail(|| format!("malformed sample_count allocated {malformed_peak} bytes (OOM risk)"));
    }

    // 5. Exact payload-length checks around a small valid Play frame.
    for count in [0u32, 1, 2, 7] {
        let expected_payload = 4 + (count as usize) * 8;
        for delta in [-2i64, -1, 0, 1, 2] {
            let len = (expected_payload as i64 + delta).max(0) as usize;
            let mut body = vec![TAG_PLAY];
            if len >= 4 {
                body.extend_from_slice(&count.to_le_bytes());
                for _ in 4..len {
                    body.push(0x5a);
                }
            } else {
                for _ in 0..len {
                    body.push(0x5a);
                }
            }
            let result = catch_unwind(AssertUnwindSafe(|| parse_request_body(&body)));
            match result {
                Ok(Ok(Request::Play { left, right })) => {
                    if delta != 0 {
                        findings.fail(|| {
                            format!("Play count={count} len delta {delta} accepted (left={left:?}, right={right:?})")
                        });
                    } else if left.len() != count as usize || right.len() != count as usize {
                        findings.fail(|| {
                            format!(
                                "Play count={count} parsed lengths left={} right={}",
                                left.len(),
                                right.len()
                            )
                        });
                    }
                }
                Ok(Ok(other)) => {
                    findings.fail(|| format!("Play body parsed as {other:?}"));
                }
                Ok(Err(_)) => {
                    if delta == 0 {
                        findings.fail(|| format!("valid Play count={count} payload len {len} rejected"));
                    }
                }
                Err(payload) => {
                    findings.fail(|| format!("parse_request_body panicked in length check: {}", panic_payload(payload)));
                }
            }
        }
    }

    // 6. Empty body / unknown tags / simple tags.
    for tag in [0x00u8, 0x06, 0x7f, 0x80, 0xff] {
        match catch_unwind(AssertUnwindSafe(|| parse_request_body(&[tag]))) {
            Ok(Err(_)) => {}
            Ok(Ok(request)) => findings.fail(|| format!("unknown tag {tag:#04x} parsed as {request:?}")),
            Err(payload) => findings.fail(|| format!("unknown tag panicked: {}", panic_payload(payload))),
        }
    }
    match catch_unwind(AssertUnwindSafe(|| parse_request_body(&[]))) {
        Ok(Err(_)) => {}
        Ok(Ok(request)) => findings.fail(|| format!("empty body parsed as {request:?}")),
        Err(payload) => findings.fail(|| format!("empty body panicked: {}", panic_payload(payload))),
    }
    for tag in [TAG_START, TAG_IS_RUNNING, TAG_STOP, TAG_SHUTDOWN] {
        let expected = match tag {
            TAG_START => Request::Start,
            TAG_IS_RUNNING => Request::IsRunning,
            TAG_STOP => Request::Stop,
            TAG_SHUTDOWN => Request::Shutdown,
            _ => unreachable!(),
        };
        match catch_unwind(AssertUnwindSafe(|| parse_request_body(&[tag]))) {
            Ok(Ok(request)) if request == expected => {}
            Ok(other) => findings.fail(|| format!("simple tag {tag:#04x} parse result {other:?}")),
            Err(payload) => findings.fail(|| format!("simple tag panicked: {}", panic_payload(payload))),
        }
    }

    // 7. Valid Play with NaN/Inf/extreme floats, 1-byte fragmented reads and interrupts.
    let mut rng = Rng::new(0x1234_5678_9ABC_DEF0);
    let count = 6u32;
    let values: Vec<f32> = vec![
        f32::NAN,
        f32::INFINITY,
        f32::NEG_INFINITY,
        f32::MAX,
        f32::MIN,
        -0.0,
    ];
    let mut payload = count.to_le_bytes().to_vec();
    for value in &values {
        payload.extend_from_slice(&value.to_le_bytes());
    }
    for _ in 0..count {
        payload.extend_from_slice(&(rng.next_u32() as f32).to_le_bytes());
    }
    let mut stream = Vec::new();
    push_frame(&mut stream, TAG_START, &[]);
    push_frame(&mut stream, TAG_PLAY, &payload);
    push_frame(&mut stream, TAG_STOP, &[]);
    push_frame(&mut stream, TAG_IS_RUNNING, &[]);
    for (min, max, interrupt) in [(1usize, 1usize, 0usize), (1, 7, 0), (1, 7, 3), (2, 5, 5), (4, 4, 2)] {
        let mut reader = ChunkReader::new(stream.clone(), min, max, interrupt, 0xABCD_0001 ^ min as u64);
        let mut requests = Vec::new();
        for _ in 0..16 {
            match catch_unwind(AssertUnwindSafe(|| read_request(&mut reader))) {
                Ok(Ok(Some(request))) => requests.push(request),
                Ok(Ok(None)) => break,
                Ok(Err(error)) => {
                    findings.fail(|| format!("fragmented valid stream (chunks {min}..={max}) error: {error}"));
                    break;
                }
                Err(payload) => {
                    findings.fail(|| {
                        format!(
                            "fragmented valid stream (chunks {min}..={max}) panicked: {}",
                            panic_payload(payload)
                        )
                    });
                    break;
                }
            }
        }
        if requests.len() != 4 {
            findings.fail(|| {
                format!(
                    "fragmented valid stream (chunks {min}..={max}, interrupt={interrupt}) read {} requests, expected 4",
                    requests.len()
                )
            });
            continue;
        }
        if requests[0] != Request::Start || requests[2] != Request::Stop || requests[3] != Request::IsRunning {
            findings.fail(|| format!("fragmented stream simple requests wrong: {:?}", requests));
        }
        match &requests[1] {
            Request::Play { left, right } => {
                if left.len() != count as usize || right.len() != count as usize {
                    findings.fail(|| format!("fragmented Play lengths left={} right={}", left.len(), right.len()));
                } else {
                    for (index, value) in values.iter().enumerate() {
                        if left[index].to_bits() != value.to_bits() {
                            findings.fail(|| {
                                format!(
                                    "fragmented Play left[{index}] bits {:#010x} expected {:#010x}",
                                    left[index].to_bits(),
                                    value.to_bits()
                                )
                            });
                        }
                    }
                }
            }
            other => findings.fail(|| format!("fragmented Play parsed as {other:?}")),
        }
    }

    // 8. Every truncation point of the valid fragmented stream: no panic / no hang, and a
    //    clean boundary must yield EOF while an interior truncation must error.
    let mut interior_errors = 0u64;
    let mut clean_boundaries = 0u64;
    for cut in 1..stream.len() {
        let truncated = stream[..cut].to_vec();
        let mut reader = ChunkReader::new(truncated, 1, 7, 5, 0xC0DE_0000 + cut as u64);
        let mut saw_error = false;
        let mut saw_eof = false;
        for _ in 0..16 {
            match catch_unwind(AssertUnwindSafe(|| read_request(&mut reader))) {
                Ok(Ok(Some(_))) => {}
                Ok(Ok(None)) => {
                    saw_eof = true;
                    break;
                }
                Ok(Err(_)) => {
                    saw_error = true;
                    break;
                }
                Err(payload) => {
                    findings.fail(|| {
                        format!("truncation at {cut} panicked: {}", panic_payload(payload))
                    });
                    break;
                }
            }
        }
        if saw_error {
            interior_errors += 1;
        }
        if saw_eof {
            clean_boundaries += 1;
        }
        if !saw_error && !saw_eof {
            findings.fail(|| format!("truncation at {cut} neither errored nor reached EOF within 16 reads"));
        }
    }
    println!(
        "[PROTO_FUZZ] truncation sweep: len={} interior_errors={interior_errors} clean_boundaries={clean_boundaries}",
        stream.len()
    );
    if interior_errors == 0 || clean_boundaries == 0 {
        findings.fail(|| {
            format!("truncation sweep unexpected: interior_errors={interior_errors} clean_boundaries={clean_boundaries}")
        });
    }

    // 9. Accept clean EOF at a frame boundary and reject a partial 4-byte header.
    let mut empty_reader = CountingReader::new(Vec::new());
    match catch_unwind(AssertUnwindSafe(|| read_request(&mut empty_reader))) {
        Ok(Ok(None)) => {}
        other => findings.fail(|| format!("empty stream did not yield clean EOF: {other:?}")),
    }
    for partial in [vec![1u8], vec![1, 0], vec![1, 0, 0]] {
        expect_err_request(partial, "partial header", findings);
    }

    // 10. Valid Play payload with large but legal sample count (4096) parses and allocates
    //     only proportionally to the already-read body.
    let big_count = 4096u32;
    let payload = play_payload(&mut rng, big_count);
    let mut body = vec![TAG_PLAY];
    body.extend_from_slice(&payload);
    reset_peak_alloc();
    match catch_unwind(AssertUnwindSafe(|| parse_request_body(&body))) {
        Ok(Ok(Request::Play { left, right })) => {
            if left.len() != big_count as usize || right.len() != big_count as usize {
                findings.fail(|| format!("4096-sample Play parsed wrong lengths {} / {}", left.len(), right.len()));
            }
        }
        other => findings.fail(|| format!("4096-sample valid Play failed: {other:?}")),
    }
    let big_peak = peak_alloc();
    println!("[PROTO_FUZZ] valid 4096-sample Play parse: peak_alloc={big_peak} bytes");
    if big_peak > (1 << 20) {
        findings.fail(|| format!("4096-sample Play allocated {big_peak} bytes (unexpectedly large)"));
    }
}

// ---------------------------------------------------------------------------------------
// Random worker cases
// ---------------------------------------------------------------------------------------

fn process_stream_case(rng: &mut Rng, stream: Vec<u8>) -> (u64, u64, u64, u64) {
    let (min, max, interrupt) = match rng.usize(6) {
        0 => (1usize, 1usize, 0usize),
        1 => (1, 2, 0),
        2 => (1, 7, 0),
        3 => (1, 7, 4),
        4 => (2, 3, 7),
        _ => (rng.usize(7) + 1, rng.usize(7) + 1, 2 + rng.usize(6)),
    };
    let max = max.max(min);
    let mut reader = ChunkReader::new(stream, min, max, interrupt, rng.next_u64());
    let mut requests = 0u64;
    let mut ok_requests = 0u64;
    let mut play_requests = 0u64;
    let mut errors = 0u64;
    for _ in 0..64 {
        match read_request(&mut reader) {
            Ok(Some(request)) => {
                requests += 1;
                ok_requests += 1;
                if let Request::Play { left, right } = request {
                    play_requests += 1;
                    if left.len() != right.len() {
                        panic!("Play parsed unequal channel lengths {} / {}", left.len(), right.len());
                    }
                }
            }
            Ok(None) => break,
            Err(_) => {
                requests += 1;
                errors += 1;
                break;
            }
        }
    }
    (requests, ok_requests, play_requests, errors)
}

fn protocol_worker(cfg: &FuzzConfig, worker: usize, seed: u64, findings: &Findings) -> (u64, Vec<(&'static str, u64)>) {
    let total = cfg.n(500_000, 2_000);
    let count = partition(total, cfg.threads, worker);
    let mut rng = Rng::new(seed);
    let mut iterations = 0u64;
    let mut body_calls = 0u64;
    let mut body_ok = 0u64;
    let mut body_play = 0u64;
    let mut body_err = 0u64;
    let mut stream_requests = 0u64;
    let mut stream_ok = 0u64;
    let mut stream_plays = 0u64;
    let mut stream_errors = 0u64;
    let mut truncated_stream_cases = 0u64;

    for iteration in 0..count {
        if findings.panicked() {
            break;
        }
        iterations += 1;
        let mut body = random_body_for_parse(&mut rng);
        let body_snapshot = body.clone();
        let body_result = catch_unwind(AssertUnwindSafe(|| parse_request_body(&body)));
        body_calls += 1;
        match body_result {
            Ok(Ok(request)) => {
                body_ok += 1;
                if let Request::Play { left, right } = request {
                    body_play += 1;
                    if left.len() != right.len() {
                        findings.fail(|| {
                            format!(
                                "worker {worker} iteration {iteration} seed {seed:#x}: parse_request_body Play unequal lengths {} / {}",
                                left.len(),
                                right.len()
                            )
                        });
                    }
                    if left.len() > 4_096 {
                        findings.fail(|| {
                            format!(
                                "worker {worker} iteration {iteration}: Play unexpectedly produced {} samples from body len {}",
                                left.len(),
                                body.len()
                            )
                        });
                    }
                }
            }
            Ok(Err(_)) => body_err += 1,
            Err(payload) => {
                findings.stop.store(true, Ordering::Relaxed);
                findings.fail(|| {
                    format!(
                        "worker {worker} iteration {iteration} seed {seed:#x}: parse_request_body panicked on {}: {}",
                        hex_snippet(&body_snapshot),
                        panic_payload(payload)
                    )
                });
                break;
            }
        }
        // Free body before creating stream data; both are small but keep memory low.
        body.clear();
        body.shrink_to_fit();

        let mut stream = random_safe_stream(&mut rng);
        // Randomly truncate a valid/mixed stream too.
        if !stream.is_empty() && rng.usize(4) == 0 {
            let cut = rng.usize(stream.len());
            stream.truncate(cut);
            truncated_stream_cases += 1;
        }
        let stream_snapshot = stream.clone();
        let stream_result = catch_unwind(AssertUnwindSafe(|| process_stream_case(&mut rng, stream)));
        match stream_result {
            Ok((requests, ok, plays, errors)) => {
                stream_requests += requests;
                stream_ok += ok;
                stream_plays += plays;
                stream_errors += errors;
            }
            Err(payload) => {
                findings.stop.store(true, Ordering::Relaxed);
                findings.fail(|| {
                    format!(
                        "worker {worker} iteration {iteration} seed {seed:#x}: fragmented read_request panicked on stream {}: {}",
                        hex_snippet(&stream_snapshot),
                        panic_payload(payload)
                    )
                });
                break;
            }
        }
    }
    (
        iterations,
        vec![
            ("body_calls", body_calls),
            ("body_ok", body_ok),
            ("body_play", body_play),
            ("body_errors", body_err),
            ("stream_requests", stream_requests),
            ("stream_ok", stream_ok),
            ("stream_plays", stream_plays),
            ("stream_errors", stream_errors),
            ("truncated_stream_cases", truncated_stream_cases),
        ],
    )
}

#[test]
fn protocol_fuzz_suite() {
    let cfg = FuzzConfig::load();
    let available = std::thread::available_parallelism().map(|n| n.get()).unwrap_or(0);
    println!(
        "[PROTO_FUZZ] ds-coils protocol suite: heavy={} scale={} threads={} available_parallelism={} seed={:#018x}",
        cfg.heavy, cfg.scale, cfg.threads, available, cfg.seed
    );
    let start = Instant::now();
    let findings = Findings::new();

    // Run boundary tests before spawning workers so allocator peak measurements are stable.
    let boundary_start = Instant::now();
    targeted_boundaries(&findings);
    let boundary_elapsed = boundary_start.elapsed();
    println!(
        "[PROTO_FUZZ] targeted boundaries: time={:.3}s violations={}",
        boundary_elapsed.as_secs_f64(),
        findings.violations.load(Ordering::Relaxed)
    );

    let workers_start = Instant::now();
    let mut total_iterations = 0u64;
    let mut counters = std::collections::BTreeMap::<&'static str, u64>::new();
    std::thread::scope(|scope| {
        let mut handles = Vec::with_capacity(cfg.threads);
        for worker in 0..cfg.threads {
            let worker_seed = cfg.seed.wrapping_add((worker as u64).wrapping_mul(GOLDEN));
            let findings_ref = &findings;
            handles.push(scope.spawn(move || {
                match catch_unwind(AssertUnwindSafe(|| protocol_worker(&cfg, worker, worker_seed, findings_ref))) {
                    Ok(result) => result,
                    Err(payload) => {
                        findings_ref.stop.store(true, Ordering::Relaxed);
                        findings_ref.fail(|| {
                            format!(
                                "worker {worker} (seed {worker_seed:#x}) panicked: {}",
                                panic_payload(payload)
                            )
                        });
                        (0, Vec::new())
                    }
                }
            }));
        }
        for handle in handles {
            match handle.join() {
                Ok((iterations, extra)) => {
                    total_iterations += iterations;
                    for (key, value) in extra {
                        *counters.entry(key).or_insert(0) += value;
                    }
                }
                Err(payload) => {
                    findings.stop.store(true, Ordering::Relaxed);
                    findings.fail(|| format!("worker thread panicked outside catch: {}", panic_payload(payload)));
                }
            }
        }
    });
    let workers_elapsed = workers_start.elapsed();
    let violations = findings.violations.load(Ordering::Relaxed);
    let extras: Vec<String> = counters.iter().map(|(key, value)| format!("{key}={value}")).collect();
    let failures = findings.stored.lock().map(|guard| guard.clone()).unwrap_or_default();
    println!(
        "[PROTO_FUZZ] random: iterations={total_iterations} workers={} time={:.3}s violations={} {}",
        cfg.threads,
        workers_elapsed.as_secs_f64(),
        violations,
        extras.join(" ")
    );
    println!(
        "[PROTO_FUZZ] TOTAL iterations={} violations={} elapsed={:.3}s",
        total_iterations,
        violations,
        start.elapsed().as_secs_f64()
    );
    for failure in &failures {
        println!("[PROTO_FUZZ][FAIL] {failure}");
    }
    assert_eq!(
        violations, 0,
        "ds-coils protocol fuzz found {violations} invariant violation(s); see [PROTO_FUZZ][FAIL] lines above"
    );
}
