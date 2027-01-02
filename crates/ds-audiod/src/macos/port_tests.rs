//! Tests for the microphone side of the shared audio region: the App writes, the HAL plug-in's
//! port reads. The C code under test is `Drivers/BluetoothAudio/shared/ds5_port.c` and
//! `ds5_app.c`; the helper itself only formats the region, so they are linked in for tests.

use std::ffi::c_void;

use super::ffi::allocate_shared_region;

extern "C" {
    fn ds5_port_attach(mem: *mut c_void, size: usize) -> *mut c_void;
    fn ds5_port_detach(port: *mut c_void);
    fn ds5_port_mic_read(port: *mut c_void, mono: *mut f32, frames: u32) -> u32;
    fn ds5_app_attach(mem: *mut c_void, size: usize) -> *mut c_void;
    fn ds5_app_detach(app: *mut c_void);
    fn ds5_app_mic_begin(app: *mut c_void) -> u64;
    fn ds5_app_mic_end(app: *mut c_void);
    fn ds5_app_mic_write(app: *mut c_void, mono: *const f32, frames: u32);
}

/// One HAL IO buffer.
const BUFFER: usize = 512;
const MS: usize = 48;
const PREBUFFER: usize = 120 * MS;
const FADE: usize = 5 * MS;

/// A formatted region with the App writing and the plug-in reading.
struct Rig {
    mem: *mut c_void,
    size: usize,
    app: *mut c_void,
    port: *mut c_void,
}

impl Rig {
    fn new() -> Self {
        let (address, size) = allocate_shared_region().expect("shared region");
        let mem = address as *mut c_void;
        let (app, port) = unsafe { (ds5_app_attach(mem, size), ds5_port_attach(mem, size)) };
        assert!(!app.is_null() && !port.is_null());
        Self { mem, size, app, port }
    }

    fn begin(&self) {
        unsafe { ds5_app_mic_begin(self.app) };
    }

    fn end(&self) {
        unsafe { ds5_app_mic_end(self.app) };
    }

    /// The App decodes `frames` samples, all of `value`.
    fn write(&self, frames: usize, value: f32) {
        let pcm = vec![value; frames];
        unsafe { ds5_app_mic_write(self.app, pcm.as_ptr(), frames as u32) };
    }

    /// One IO cycle of the plug-in: the buffer it hands to the client.
    fn read(&self) -> Vec<f32> {
        let mut pcm = vec![f32::NAN; BUFFER];
        unsafe { ds5_port_mic_read(self.port, pcm.as_mut_ptr(), BUFFER as u32) };
        assert!(pcm.iter().all(|v| v.is_finite()), "every sample of the buffer is written");
        pcm
    }
}

impl Drop for Rig {
    fn drop(&mut self) {
        unsafe {
            ds5_port_detach(self.port);
            ds5_app_detach(self.app);
            libc::munmap(self.mem, self.size);
        }
    }
}

fn silent(pcm: &[f32]) -> bool {
    pcm.iter().all(|&v| v == 0.0)
}

#[test]
fn audio_starts_once_the_prebuffer_is_queued_and_fades_in() {
    let rig = Rig::new();
    rig.begin();
    rig.write(PREBUFFER - MS, 0.5);
    assert!(silent(&rig.read()), "one millisecond short is not enough");
    rig.write(MS, 0.5);
    let first = rig.read();
    assert_eq!(first[0], 0.0);
    assert!(first[..FADE].windows(2).all(|pair| pair[0] < pair[1]), "rises out of silence");
    assert!(first[FADE..].iter().all(|&v| v == 0.5));
    assert!(rig.read().iter().all(|&v| v == 0.5), "no fade once running");
}

#[test]
fn an_underrun_costs_only_the_missing_audio() {
    let rig = Rig::new();
    rig.begin();
    rig.write(PREBUFFER, 0.5);
    while !silent(&rig.read()) {}
    // The stream is late, then 20 ms arrive: they are played at once, not held back for a
    // second prebuffer.
    let late = 20 * MS;
    rig.write(late, 0.5);
    let resumed: Vec<f32> = (0..2).flat_map(|_| rig.read()).collect();
    assert_eq!(resumed[0], 0.0);
    assert!(resumed[..FADE].windows(2).all(|pair| pair[0] < pair[1]), "fades in after the gap");
    assert!(resumed[FADE..late - FADE].iter().all(|&v| v == 0.5));
    assert!(resumed[late - FADE..late].windows(2).all(|pair| pair[0] > pair[1]), "and out into the next");
    assert!(resumed[late - 1].abs() < 0.01);
    assert!(silent(&resumed[late..]));
}

#[test]
fn a_stream_that_stopped_prebuffers_again() {
    let rig = Rig::new();
    rig.begin();
    rig.write(PREBUFFER, 0.5);
    while !silent(&rig.read()) {}
    // More than 100 ms of reads with nothing to read.
    for _ in 0..10 {
        assert!(silent(&rig.read()));
    }
    rig.write(PREBUFFER - MS, 0.5);
    assert!(silent(&rig.read()));
    rig.write(MS, 0.5);
    assert!(!silent(&rig.read()));
}

#[test]
fn audio_left_from_a_closed_session_is_never_read() {
    let rig = Rig::new();
    rig.begin();
    rig.write(100 * MS, 0.9);
    // The client stops reading; the microphone closes with audio still queued.
    rig.end();
    assert!(silent(&rig.read()), "a new client reads silence, not the old tail");

    rig.begin();
    rig.write(PREBUFFER + BUFFER, 0.5);
    let fresh: Vec<f32> = (0..2).flat_map(|_| rig.read()).collect();
    assert!(fresh.iter().all(|&v| v <= 0.5), "nothing of the 0.9 session");
    assert!(fresh[FADE..BUFFER].iter().all(|&v| v == 0.5));
}

#[test]
fn a_new_app_process_discards_what_the_last_one_queued() {
    let rig = Rig::new();
    rig.begin();
    rig.write(100 * MS, 0.9);
    // The App crashed without closing its session and a new one attaches.
    let next = unsafe { ds5_app_attach(rig.mem, rig.size) };
    assert!(!next.is_null());
    assert!(silent(&rig.read()));
    unsafe { ds5_app_detach(next) };
}
