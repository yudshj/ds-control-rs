//! macOS main loop: stdin/stdout protocol → CoreAudio AUHAL voice-coil output + HapticMixer.

mod audio;
mod reclaim;

use std::ffi::c_int;
use std::io::{self, BufReader, BufWriter, Write};
use std::sync::Arc;

use ds_core::haptic::HapticMixer;
use parking_lot::Mutex;

use crate::protocol::{self, Request};
use audio::VoiceCoilOutput;

/// On macOS every deallocation from the audio callback thread is deferred to the main loop;
/// see `reclaim.rs`. Outside the callback this is exactly the system allocator.
#[global_allocator]
static GLOBAL_ALLOCATOR: reclaim::DeferredAllocator = reclaim::DeferredAllocator;

extern "C" {
    fn signal(sig: c_int, handler: usize) -> usize;
}

/// Darwin `SIG_IGN`.
const SIG_IGN: usize = 1;

pub fn run() {
    // The App may close its end of the pipe at any time; a broken stdout must end this helper
    // cleanly instead of killing it with SIGPIPE in the middle of an audio callback.
    unsafe {
        signal(libc::SIGPIPE, SIG_IGN);
    }

    let mixer = Arc::new(Mutex::new(HapticMixer::new(48_000)));
    let mut output = VoiceCoilOutput::new(Arc::clone(&mixer));

    let stdin = io::stdin();
    let stdout = io::stdout();
    let mut reader = BufReader::new(stdin.lock());
    let mut writer = BufWriter::new(stdout.lock());

    let mut exit_code = 0i32;

    loop {
        // Free buffers that the render callback retired while it was dropping finished clips.
        // This never runs on the real-time audio thread.
        reclaim::drain_deferred();
        match protocol::read_request(&mut reader) {
            // EOF at a frame boundary: the App closed stdin and expects this helper to end.
            Ok(None) => break,
            Ok(Some(Request::Shutdown)) => break,
            Ok(Some(Request::Start)) => {
                let result = output.start();
                if let Err(message) = &result {
                    let _ = writeln!(io::stderr(), "ds-coils: start failed: {message}");
                }
                let reply: Result<(), &str> = match &result {
                    Ok(()) => Ok(()),
                    Err(message) => Err(message.as_str()),
                };
                if protocol::write_start_reply(&mut writer, reply).is_err() {
                    // stdout closed: the App is gone.
                    break;
                }
            }
            Ok(Some(Request::IsRunning)) => {
                let running = output.is_running();
                if protocol::write_is_running_reply(&mut writer, running).is_err() {
                    break;
                }
            }
            Ok(Some(Request::Play { left, right })) => {
                if !left.is_empty() && left.len() == right.len() {
                    mixer.lock().play_owned(left, right);
                }
            }
            Ok(Some(Request::Stop)) => {
                mixer.lock().clear();
            }
            Err(error) => {
                let _ = writeln!(io::stderr(), "ds-coils: protocol error: {error}");
                exit_code = 1;
                break;
            }
        }
    }

    // Clean shutdown: stop and dispose the AUHAL unit before exiting. The mixer's clips die with us.
    output.stop();
    reclaim::drain_deferred();
    let _ = writer.flush();
    std::process::exit(exit_code);
}
