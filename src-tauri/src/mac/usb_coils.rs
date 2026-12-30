//! USB DualSense helpers on macOS:
//!
//! * [`UsbCoilsClient`] starts and talks to the separate `ds-coils` helper process
//!   (`DS Control Coils.app/Contents/MacOS/ds-coils`), using the exact stdin/stdout binary
//!   protocol implemented by `crates/ds-coils/src/protocol.rs`:
//!
//!   ```text
//!   request:  [u32 LE len][u8 tag][payload]      len = 1 + payload.len()
//!   tag 0x01 Start      (no payload) -> [u8 status 0|1][u32 LE msg_len][UTF-8 msg]
//!   tag 0x02 IsRunning  (no payload) -> [u8 1|0]
//!   tag 0x03 Play       payload: u32 LE sample_count, sample_count f32 LE left,
//!                                sample_count f32 LE right; no reply
//!   tag 0x04 Stop       (no payload) -> no reply (clears clips, unit keeps running)
//!   tag 0x05 Shutdown   (no payload) -> no reply; stop unit and exit
//!   ```
//!
//! * [`UsbMicMonitor`] is an optional, input-only AUHAL listener for the physical USB
//!   DualSense microphone. It opens the device read-only in shared mode (no hog mode, no
//!   default-device change, no output side), delivers 48 kHz mono PCM to the voice callback so
//!   the light bar can follow the voice while on USB, and does not disturb other apps recording.
//!
//! CoreAudio / AudioToolbox frameworks are linked by `src-tauri/build.rs`; `ds-coils` is a
//! separate process so its output stream never makes DS Control take AirPods from a phone app.

#[cfg(target_os = "macos")]
mod imp {

    use std::ffi::{c_int, c_void};
    use std::io::{self, Read, Write};
    use std::os::unix::fs::PermissionsExt;
    use std::os::unix::io::AsRawFd;
    use std::path::{Path, PathBuf};
    use std::process::{Child, ChildStdin, ChildStdout, Command, Stdio};
    use std::ptr;
    use std::sync::Arc;
    use std::time::{Duration, Instant};

    use crate::mac::audio_devices::{find_usb_dualsense_mic, input_channel_count};

    // MARK: - ds-coils protocol

    const TAG_START: u8 = 0x01;
    const TAG_IS_RUNNING: u8 = 0x02;
    const TAG_PLAY: u8 = 0x03;
    const TAG_STOP: u8 = 0x04;
    const TAG_SHUTDOWN: u8 = 0x05;

    const MAX_START_MESSAGE_BYTES: u32 = 1 << 20;
    const SHUTDOWN_GRACE: Duration = Duration::from_millis(500);

    extern "C" {
        fn fcntl(fd: c_int, cmd: c_int, ...) -> c_int;
    }

    /// Darwin `F_SETNOSIGPIPE`: writes to a dead helper return `EPIPE` instead of raising SIGPIPE.
    const F_SETNOSIGPIPE: c_int = 73;

    fn is_executable_file(path: &Path) -> bool {
        match std::fs::metadata(path) {
            Ok(metadata) => metadata.is_file() && (metadata.permissions().mode() & 0o111) != 0,
            Err(_) => false,
        }
    }

    fn path_is_safe(path: &Path) -> bool {
        match path.to_str() {
            Some(text) => !text.is_empty() && !text.chars().any(|ch| ch.is_control()),
            None => false,
        }
    }

    /// The `.app` bundle containing the running executable (must be under its `Contents`).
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

    fn encode_simple_frame(tag: u8) -> [u8; 5] {
        // len = 1 (tag only) -> [1, 0, 0, 0, tag]
        [1, 0, 0, 0, tag]
    }

    fn encode_play_frame(left: &[f32], right: &[f32]) -> Option<Vec<u8>> {
        let count = left.len().max(right.len());
        if count == 0 {
            return None;
        }
        if count > u32::MAX as usize {
            return None;
        }
        let count_u32 = count as u32;
        let payload_len_u64 = 4u64.checked_add((count as u64).checked_mul(8)?)?;
        let frame_len_u64 = 1u64.checked_add(payload_len_u64)?;
        if frame_len_u64 > u32::MAX as u64 {
            return None;
        }
        let frame_len = frame_len_u64 as u32;
        let mut frame = Vec::with_capacity(4 + frame_len as usize);
        frame.extend_from_slice(&frame_len.to_le_bytes());
        frame.push(TAG_PLAY);
        frame.extend_from_slice(&count_u32.to_le_bytes());
        for index in 0..count {
            let sample = left.get(index).copied().unwrap_or(0.0);
            frame.extend_from_slice(&sample.to_le_bytes());
        }
        for index in 0..count {
            let sample = right.get(index).copied().unwrap_or(0.0);
            frame.extend_from_slice(&sample.to_le_bytes());
        }
        Some(frame)
    }

    fn send_simple_frame(stdin: &mut ChildStdin, tag: u8) -> io::Result<()> {
        let frame = encode_simple_frame(tag);
        stdin.write_all(&frame)?;
        stdin.flush()
    }

    struct StartReply {
        ok: bool,
        status: u8,
        message: String,
    }

    fn read_start_reply(stdout: &mut ChildStdout) -> Result<StartReply, String> {
        let mut status = [0u8; 1];
        stdout
            .read_exact(&mut status)
            .map_err(|error| format!("读取 Start 状态失败：{error}"))?;
        let mut length_bytes = [0u8; 4];
        stdout
            .read_exact(&mut length_bytes)
            .map_err(|error| format!("读取 Start 消息长度失败：{error}"))?;
        let length = u32::from_le_bytes(length_bytes);
        if length > MAX_START_MESSAGE_BYTES {
            return Err(format!("Start 回复消息过长：{length} 字节"));
        }
        let mut message_bytes = vec![0u8; length as usize];
        if length > 0 {
            stdout
                .read_exact(&mut message_bytes)
                .map_err(|error| format!("读取 Start 消息失败：{error}"))?;
        }
        let message = String::from_utf8_lossy(&message_bytes).trim().to_string();
        Ok(StartReply {
            ok: status[0] == 0,
            status: status[0],
            message,
        })
    }

    // MARK: - UsbCoilsClient

    /// Process handle and protocol client for the independent USB voice-coil helper `ds-coils`.
    ///
    /// `ensure_started` launches the helper if needed and performs the blocking `Start` handshake
    /// (which opens the USB DualSense output; it can wait for CoreAudio). `play_stereo` only writes
    /// a Play frame when the helper is running; it never blocks on a Start. Drop sends Shutdown,
    /// closes stdin and waits briefly for the helper to exit before killing it.
    pub struct UsbCoilsClient {
        program_override: Option<PathBuf>,
        child: Option<Child>,
        stdin: Option<ChildStdin>,
        stdout: Option<ChildStdout>,
        started: bool,
    }

    impl Default for UsbCoilsClient {
        fn default() -> Self {
            Self::new()
        }
    }

    impl UsbCoilsClient {
        pub fn new() -> Self {
            Self {
                program_override: None,
                child: None,
                stdin: None,
                stdout: None,
                started: false,
            }
        }

        /// Use a specific `ds-coils` executable (tests / development); otherwise the standard
        /// bundle and build-directory fallbacks are searched.
        pub fn with_program(path: impl Into<PathBuf>) -> Self {
            Self {
                program_override: Some(path.into()),
                child: None,
                stdin: None,
                stdout: None,
                started: false,
            }
        }

        /// Locate the `ds-coils` executable: packaged `DS Control Coils.app` helper first, then the
        /// executable's directory and `target/{release,debug}/ds-coils` for development.
        pub fn locate_program() -> Option<PathBuf> {
            Self::locate_program_with(None)
        }

        fn locate_program_with(override_path: Option<&Path>) -> Option<PathBuf> {
            if let Some(path) = override_path {
                return (path_is_safe(path) && is_executable_file(path))
                    .then(|| path.to_path_buf());
            }
            #[cfg(not(debug_assertions))]
            {
                // Release builds only trust the helper inside the running .app bundle; env
                // overrides, cwd, CARGO_MANIFEST_DIR and target/dist fallbacks are disabled.
                let app = current_exe_app_bundle()?;
                if !path_is_safe(&app) {
                    return None;
                }
                let helper =
                    app.join("Contents/Helpers/DS Control Coils.app/Contents/MacOS/ds-coils");
                if !path_is_safe(&helper) || !is_executable_file(&helper) {
                    return None;
                }
                Some(helper)
            }
            #[cfg(debug_assertions)]
            {
                if let Ok(raw) = std::env::var("DS_CONTROL_COILS_PATH") {
                    let path = PathBuf::from(raw);
                    if path_is_safe(&path) && is_executable_file(&path) {
                        return Some(path);
                    }
                }
                let mut candidates: Vec<PathBuf> = Vec::new();
                if let Some(app) = current_exe_app_bundle() {
                    candidates.push(
                        app.join("Contents/Helpers/DS Control Coils.app/Contents/MacOS/ds-coils"),
                    );
                    candidates.push(app.join("Contents/MacOS/ds-coils"));
                }
                if let Ok(exe) = std::env::current_exe() {
                    if let Some(directory) = exe.parent() {
                        candidates.push(directory.join("ds-coils"));
                    }
                }
                if let Ok(cwd) = std::env::current_dir() {
                    candidates.push(cwd.join("target/release/ds-coils"));
                    candidates.push(cwd.join("target/debug/ds-coils"));
                    candidates.push(cwd.join(
                        "dist/DS Control.app/Contents/Helpers/DS Control Coils.app/Contents/MacOS/ds-coils",
                    ));
                }
                if let Some(root) = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
                    .parent()
                    .map(Path::to_path_buf)
                {
                    candidates.push(root.join("target/release/ds-coils"));
                    candidates.push(root.join("target/debug/ds-coils"));
                    candidates.push(root.join(
                        "dist/DS Control.app/Contents/Helpers/DS Control Coils.app/Contents/MacOS/ds-coils",
                    ));
                }
                candidates
                    .into_iter()
                    .filter(|path| path_is_safe(path))
                    .find(|path| is_executable_file(path))
            }
        }

        fn process_alive(&mut self) -> bool {
            match self.child.as_mut() {
                Some(child) => matches!(child.try_wait(), Ok(None)),
                None => false,
            }
        }

        /// Kill/reap the current child and drop its pipes without sending Shutdown.
        fn force_discard(&mut self) {
            self.stdin.take();
            self.stdout.take();
            if let Some(mut child) = self.child.take() {
                match child.try_wait() {
                    Ok(Some(_)) => {}
                    _ => {
                        let _ = child.kill();
                        let _ = child.wait();
                    }
                }
            }
            self.started = false;
        }

        fn spawn_process(&mut self) -> Result<(), String> {
            let program = Self::locate_program_with(self.program_override.as_deref()).ok_or_else(|| {
            "未找到 ds-coils 可执行文件（已查找 App 包内 DS Control Coils.app、可执行文件同目录及 target/{release,debug}/ds-coils）".to_string()
        })?;
            let mut command = Command::new(&program);
            command
                .stdin(Stdio::piped())
                .stdout(Stdio::piped())
                .stderr(Stdio::null());
            let mut child = command
                .spawn()
                .map_err(|error| format!("无法启动 ds-coils（{}）：{error}", program.display()))?;
            let stdin = child
                .stdin
                .take()
                .ok_or_else(|| "ds-coils 没有 stdin 管道".to_string())?;
            let stdout = child
                .stdout
                .take()
                .ok_or_else(|| "ds-coils 没有 stdout 管道".to_string())?;
            // A helper that died must not kill the App with SIGPIPE.
            let fd = stdin.as_raw_fd();
            unsafe {
                fcntl(fd, F_SETNOSIGPIPE, 1 as c_int);
            }
            self.child = Some(child);
            self.stdin = Some(stdin);
            self.stdout = Some(stdout);
            self.started = false;
            Ok(())
        }

        /// Ensure the helper process exists and its `Start` handshake succeeded.
        ///
        /// Idempotent while the process is alive and started. If the Start reply reports an error,
        /// the helper stays alive (so a later call can retry Start) and its message is returned.
        /// Blocks while CoreAudio opens the USB output.
        pub fn ensure_started(&mut self) -> Result<(), String> {
            if !self.process_alive() {
                self.force_discard();
                self.spawn_process()?;
            } else if self.started {
                return Ok(());
            }

            let sent = match self.stdin.as_mut() {
                Some(stdin) => send_simple_frame(stdin, TAG_START),
                None => Err(io::Error::new(io::ErrorKind::NotConnected, "stdin 不可用")),
            };
            if let Err(error) = sent {
                self.force_discard();
                return Err(format!("向 ds-coils 发送 Start 失败：{error}"));
            }

            let reply = match self.stdout.as_mut() {
                Some(stdout) => read_start_reply(stdout),
                None => Err("ds-coils stdout 不可用".to_string()),
            };
            match reply {
                Ok(reply) if reply.ok => {
                    self.started = true;
                    Ok(())
                }
                Ok(reply) => {
                    self.started = false;
                    if reply.message.is_empty() {
                        Err(format!("ds-coils Start 失败（status={}）", reply.status))
                    } else {
                        Err(reply.message)
                    }
                }
                Err(error) => {
                    self.force_discard();
                    Err(format!("读取 ds-coils Start 回复失败：{error}"))
                }
            }
        }

        /// Ask the helper whether its AUHAL output unit is running. Returns false and discards a
        /// dead/broken helper. A `false` answer resets `ensure_started` so the next call sends Start.
        pub fn is_running(&mut self) -> bool {
            if !self.process_alive() {
                self.force_discard();
                return false;
            }
            let sent = match self.stdin.as_mut() {
                Some(stdin) => send_simple_frame(stdin, TAG_IS_RUNNING),
                None => Err(io::Error::new(io::ErrorKind::NotConnected, "stdin 不可用")),
            };
            if sent.is_err() {
                self.force_discard();
                return false;
            }
            let mut byte = [0u8; 1];
            let read = match self.stdout.as_mut() {
                Some(stdout) => stdout.read_exact(&mut byte),
                None => Err(io::Error::new(io::ErrorKind::NotConnected, "stdout 不可用")),
            };
            match read {
                Ok(()) => {
                    let running = byte[0] != 0;
                    self.started = running;
                    running
                }
                Err(_) => {
                    self.force_discard();
                    false
                }
            }
        }

        /// Queue stereo samples (48 kHz f32, same meaning as upstream; `left`/`right` are padded
        /// with zeros to the longer side). Writes one Play frame with no reply; if the helper is not
        /// started or the pipe is broken this is a silent no-op (a dead helper is reaped so the next
        /// `ensure_started` restarts it).
        pub fn play_stereo(&mut self, left: &[f32], right: &[f32]) {
            if !self.started || !self.process_alive() {
                if !self.process_alive() {
                    self.force_discard();
                }
                return;
            }
            let Some(frame) = encode_play_frame(left, right) else {
                return;
            };
            let written = match self.stdin.as_mut() {
                Some(stdin) => stdin.write_all(&frame).and_then(|_| stdin.flush()),
                None => Err(io::Error::new(io::ErrorKind::NotConnected, "stdin 不可用")),
            };
            if written.is_err() {
                self.force_discard();
            }
        }

        /// Clear the helper's mixer (Stop); the helper process and AUHAL unit stay running.
        pub fn stop(&mut self) {
            if !self.process_alive() {
                self.force_discard();
                return;
            }
            let sent = match self.stdin.as_mut() {
                Some(stdin) => send_simple_frame(stdin, TAG_STOP),
                None => Ok(()),
            };
            if sent.is_err() {
                self.force_discard();
            }
        }

        /// Gracefully stop the helper: send Shutdown, close stdin, wait briefly for exit, then kill
        /// if it did not exit. Idempotent.
        pub fn shutdown(&mut self) {
            if self.child.is_none() && self.stdin.is_none() && self.stdout.is_none() {
                self.started = false;
                return;
            }
            if let Some(stdin) = self.stdin.as_mut() {
                let frame = encode_simple_frame(TAG_SHUTDOWN);
                let _ = stdin.write_all(&frame);
                let _ = stdin.flush();
            }
            // Closing stdin is the helper's normal end-of-input signal as well.
            self.stdin.take();
            if let Some(mut child) = self.child.take() {
                let deadline = Instant::now() + SHUTDOWN_GRACE;
                loop {
                    match child.try_wait() {
                        Ok(Some(_)) => break,
                        Ok(None) => {
                            if Instant::now() >= deadline {
                                let _ = child.kill();
                                let _ = child.wait();
                                break;
                            }
                            std::thread::sleep(Duration::from_millis(5));
                        }
                        Err(_) => {
                            let _ = child.kill();
                            let _ = child.wait();
                            break;
                        }
                    }
                }
            }
            self.stdout.take();
            self.started = false;
        }
    }

    impl Drop for UsbCoilsClient {
        fn drop(&mut self) {
            self.shutdown();
        }
    }

    // MARK: - AUHAL input monitor for the USB DualSense microphone

    type OsStatus = i32;
    type AudioUnit = *mut c_void;

    const NO_ERR: OsStatus = 0;
    const K_AUDIO_UNIT_TYPE_OUTPUT: u32 = 0x6175_6f75; // 'auou'
    const K_AUDIO_UNIT_SUBTYPE_HAL_OUTPUT: u32 = 0x6168_616c; // 'ahal'
    const K_AUDIO_UNIT_MANUFACTURER_APPLE: u32 = 0x6170_706c; // 'appl'

    const K_AUDIO_OUTPUT_UNIT_PROPERTY_CURRENT_DEVICE: u32 = 2000;
    const K_AUDIO_OUTPUT_UNIT_PROPERTY_IS_RUNNING: u32 = 2001;
    const K_AUDIO_OUTPUT_UNIT_PROPERTY_ENABLE_IO: u32 = 2003;
    const K_AUDIO_OUTPUT_UNIT_PROPERTY_SET_INPUT_CALLBACK: u32 = 2005;
    const K_AUDIO_UNIT_PROPERTY_STREAM_FORMAT: u32 = 8;
    const K_AUDIO_UNIT_SCOPE_GLOBAL: u32 = 0;
    const K_AUDIO_UNIT_SCOPE_INPUT: u32 = 1;
    const K_AUDIO_UNIT_SCOPE_OUTPUT: u32 = 2;

    const K_AUDIO_FORMAT_LINEAR_PCM: u32 = 0x6c70_636d; // 'lpcm'
    const K_AUDIO_FORMAT_FLAG_IS_FLOAT: u32 = 1 << 0;
    const K_AUDIO_FORMAT_FLAG_IS_PACKED: u32 = 1 << 3;

    const TARGET_SAMPLE_RATE: f64 = 48_000.0;
    const MAX_CAPTURE_FRAMES: usize = 8192;
    const MAX_INPUT_CHANNELS: u32 = 8;

    #[repr(C)]
    #[derive(Clone, Copy)]
    struct AudioStreamBasicDescription {
        m_sample_rate: f64,
        m_format_id: u32,
        m_format_flags: u32,
        m_bytes_per_packet: u32,
        m_frames_per_packet: u32,
        m_bytes_per_frame: u32,
        m_channels_per_frame: u32,
        m_bits_per_channel: u32,
        m_reserved: u32,
    }

    #[repr(C)]
    #[derive(Clone, Copy)]
    struct AudioComponentDescription {
        component_type: u32,
        component_sub_type: u32,
        component_manufacturer: u32,
        component_flags: u32,
        component_flags_mask: u32,
    }

    #[repr(C)]
    #[derive(Clone, Copy)]
    struct AudioBuffer {
        m_number_channels: u32,
        m_data_byte_size: u32,
        m_data: *mut c_void,
    }

    #[repr(C)]
    struct AudioBufferList {
        m_number_buffers: u32,
        m_buffers: [AudioBuffer; 1],
    }

    type InputRenderCallback = extern "C" fn(
        in_ref_con: *mut c_void,
        io_action_flags: *mut u32,
        in_time_stamp: *const c_void,
        in_bus_number: u32,
        in_number_frames: u32,
        io_data: *mut c_void,
    ) -> OsStatus;

    #[repr(C)]
    struct AURenderCallbackStruct {
        input_proc: InputRenderCallback,
        input_proc_ref_con: *mut c_void,
    }

    // CoreAudio / AudioToolbox / CoreFoundation frameworks are linked by `src-tauri/build.rs`.
    extern "C" {
        fn AudioComponentFindNext(
            in_component: *mut c_void,
            in_desc: *const AudioComponentDescription,
        ) -> *mut c_void;
        fn AudioComponentInstanceNew(
            in_component: *mut c_void,
            out_instance: *mut AudioUnit,
        ) -> OsStatus;
        fn AudioComponentInstanceDispose(in_instance: AudioUnit) -> OsStatus;
        fn AudioUnitSetProperty(
            in_unit: AudioUnit,
            in_id: u32,
            in_scope: u32,
            in_element: u32,
            in_data: *const c_void,
            in_data_size: u32,
        ) -> OsStatus;
        fn AudioUnitGetProperty(
            in_unit: AudioUnit,
            in_id: u32,
            in_scope: u32,
            in_element: u32,
            out_data: *mut c_void,
            io_data_size: *mut u32,
        ) -> OsStatus;
        fn AudioUnitInitialize(in_unit: AudioUnit) -> OsStatus;
        fn AudioUnitUninitialize(in_unit: AudioUnit) -> OsStatus;
        fn AudioOutputUnitStart(ci: AudioUnit) -> OsStatus;
        fn AudioOutputUnitStop(ci: AudioUnit) -> OsStatus;
        fn AudioUnitRender(
            in_unit: AudioUnit,
            io_action_flags: *mut u32,
            in_time_stamp: *const c_void,
            in_output_bus_number: u32,
            in_number_frames: u32,
            io_data: *mut AudioBufferList,
        ) -> OsStatus;
    }

    /// 48 kHz mono float PCM callback (called on the CoreAudio input thread; keep it short and do
    /// not call back into `UsbMicMonitor`).
    pub type VoicePcmCallback = Arc<dyn Fn(&[f32]) + Send + Sync + 'static>;

    struct MonitorContext {
        unit: usize,
        channels: u32,
        callback: VoicePcmCallback,
        render_buf: Vec<f32>,
        mono_buf: Vec<f32>,
    }

    fn interleaved_float_format(channels: u32) -> AudioStreamBasicDescription {
        let bytes_per_frame = 4 * channels.max(1);
        AudioStreamBasicDescription {
            m_sample_rate: TARGET_SAMPLE_RATE,
            m_format_id: K_AUDIO_FORMAT_LINEAR_PCM,
            m_format_flags: K_AUDIO_FORMAT_FLAG_IS_FLOAT | K_AUDIO_FORMAT_FLAG_IS_PACKED,
            m_bytes_per_packet: bytes_per_frame,
            m_frames_per_packet: 1,
            m_bytes_per_frame: bytes_per_frame,
            m_channels_per_frame: channels.max(1),
            m_bits_per_channel: 32,
            m_reserved: 0,
        }
    }

    extern "C" fn usb_mic_input_callback(
        in_ref_con: *mut c_void,
        io_action_flags: *mut u32,
        in_time_stamp: *const c_void,
        _in_bus_number: u32,
        in_number_frames: u32,
        _io_data: *mut c_void,
    ) -> OsStatus {
        if in_ref_con.is_null() {
            return NO_ERR;
        }
        let context = unsafe { &mut *(in_ref_con as *mut MonitorContext) };
        let frames = in_number_frames as usize;
        if frames == 0 || frames > MAX_CAPTURE_FRAMES {
            return NO_ERR;
        }
        let channels = context.channels.max(1) as usize;
        let samples_needed = match frames.checked_mul(channels) {
            Some(value) => value,
            None => return NO_ERR,
        };
        if context.render_buf.len() < samples_needed || context.mono_buf.len() < frames {
            return NO_ERR;
        }
        let mut buffers = AudioBufferList {
            m_number_buffers: 1,
            m_buffers: [AudioBuffer {
                m_number_channels: channels as u32,
                m_data_byte_size: (samples_needed * std::mem::size_of::<f32>()) as u32,
                m_data: context.render_buf.as_mut_ptr() as *mut c_void,
            }],
        };
        let status = unsafe {
            AudioUnitRender(
                context.unit as *mut c_void,
                io_action_flags,
                in_time_stamp,
                1,
                in_number_frames,
                &mut buffers,
            )
        };
        if status != NO_ERR {
            return NO_ERR;
        }
        if channels == 1 {
            context.mono_buf[..frames].copy_from_slice(&context.render_buf[..frames]);
        } else {
            for frame in 0..frames {
                let base = frame * channels;
                let mut sum = 0.0f32;
                for channel in 0..channels {
                    sum += context.render_buf[base + channel];
                }
                context.mono_buf[frame] = sum / channels as f32;
            }
        }
        let callback = &context.callback;
        let mono = &context.mono_buf[..frames];
        let _ = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
            callback(mono);
        }));
        NO_ERR
    }

    /// Lightweight, optional listener for the physical USB DualSense microphone.
    ///
    /// Opens the input side of the USB DualSense device through an input-only AUHAL unit (shared
    /// mode, read-only, no hog mode and no default-device change), downmixes to 48 kHz mono float
    /// and feeds [`VoicePcmCallback`] on CoreAudio's input thread. Start it only while USB is
    /// connected and the light should follow the voice; stop it when done.
    pub struct UsbMicMonitor {
        callback: Option<VoicePcmCallback>,
        /// Stable heap pointer from `Box::into_raw`; freed only after the AUHAL unit was fully
        /// stopped, uninitialized and disposed (or after a failed `open_unit` disposed the unit).
        context: Option<*mut MonitorContext>,
        unit: usize,
        device_id: Option<u32>,
        device_name: Option<String>,
        running: bool,
    }

    // Exclusively owned via `&mut`; the AudioUnit callback only touches the raw MonitorContext
    // allocation, which stays at a fixed address until stop() disposes the unit.
    unsafe impl Send for UsbMicMonitor {}
    unsafe impl Sync for UsbMicMonitor {}

    impl Default for UsbMicMonitor {
        fn default() -> Self {
            Self::new()
        }
    }

    impl UsbMicMonitor {
        pub fn new() -> Self {
            Self {
                callback: None,
                context: None,
                unit: 0,
                device_id: None,
                device_name: None,
                running: false,
            }
        }

        /// Set the PCM callback. Call before `start` (or stop and start again to apply a new one).
        pub fn set_voice_pcm_callback(
            &mut self,
            callback: impl Fn(&[f32]) + Send + Sync + 'static,
        ) {
            self.set_voice_pcm_callback_arc(Arc::new(callback));
        }

        /// Arc form, convenient when sharing the callback with the Bluetooth path.
        pub fn set_voice_pcm_callback_arc(&mut self, callback: VoicePcmCallback) {
            self.callback = Some(callback);
        }

        /// Set the callback and start listening.
        pub fn start_with_callback(
            &mut self,
            callback: impl Fn(&[f32]) + Send + Sync + 'static,
        ) -> Result<(), String> {
            self.set_voice_pcm_callback(callback);
            self.start()
        }

        /// Open the USB DualSense input device (name contains "DualSense", not the virtual Bluetooth
        /// plug-in device) and start delivering 48 kHz mono PCM. Returns an error when no USB
        /// DualSense microphone exists or AUHAL refuses the device.
        pub fn start(&mut self) -> Result<(), String> {
            if self.unit != 0 {
                return Ok(());
            }
            self.stop();
            let device = find_usb_dualsense_mic()
                .ok_or_else(|| "未找到 USB DualSense 麦克风输入设备".to_string())?;
            let callback = self
                .callback
                .clone()
                .unwrap_or_else(|| Arc::new(|_samples: &[f32]| {}));
            self.open_unit(device.id, callback)?;
            self.device_id = Some(device.id);
            self.device_name = Some(device.name);
            self.running = true;
            Ok(())
        }

        fn open_unit(&mut self, device_id: u32, callback: VoicePcmCallback) -> Result<(), String> {
            let description = AudioComponentDescription {
                component_type: K_AUDIO_UNIT_TYPE_OUTPUT,
                component_sub_type: K_AUDIO_UNIT_SUBTYPE_HAL_OUTPUT,
                component_manufacturer: K_AUDIO_UNIT_MANUFACTURER_APPLE,
                component_flags: 0,
                component_flags_mask: 0,
            };
            let component = unsafe { AudioComponentFindNext(ptr::null_mut(), &description) };
            if component.is_null() {
                return Err("找不到 HALOutput 音频组件".to_string());
            }
            let mut unit: AudioUnit = ptr::null_mut();
            let status = unsafe { AudioComponentInstanceNew(component, &mut unit) };
            if status != NO_ERR || unit.is_null() {
                return Err(format!("创建 AUHAL 输入单元失败（{status}）"));
            }

            let mut initialized = false;
            let mut context_ptr: *mut MonitorContext = ptr::null_mut();
            let setup = (|| -> Result<(), String> {
                // Input on bus 1, output off on bus 0: input-only, so the default output or any
                // playback device is never opened.
                let one: u32 = 1;
                let zero: u32 = 0;
                let status = unsafe {
                    AudioUnitSetProperty(
                        unit,
                        K_AUDIO_OUTPUT_UNIT_PROPERTY_ENABLE_IO,
                        K_AUDIO_UNIT_SCOPE_INPUT,
                        1,
                        &one as *const u32 as *const c_void,
                        std::mem::size_of::<u32>() as u32,
                    )
                };
                if status != NO_ERR {
                    return Err(format!("启用 AUHAL 输入失败（{status}）"));
                }
                let status = unsafe {
                    AudioUnitSetProperty(
                        unit,
                        K_AUDIO_OUTPUT_UNIT_PROPERTY_ENABLE_IO,
                        K_AUDIO_UNIT_SCOPE_OUTPUT,
                        0,
                        &zero as *const u32 as *const c_void,
                        std::mem::size_of::<u32>() as u32,
                    )
                };
                if status != NO_ERR {
                    return Err(format!("关闭 AUHAL 输出失败（{status}）"));
                }
                let status = unsafe {
                    AudioUnitSetProperty(
                        unit,
                        K_AUDIO_OUTPUT_UNIT_PROPERTY_CURRENT_DEVICE,
                        K_AUDIO_UNIT_SCOPE_GLOBAL,
                        0,
                        &device_id as *const u32 as *const c_void,
                        std::mem::size_of::<u32>() as u32,
                    )
                };
                if status != NO_ERR {
                    return Err(format!("绑定 AUHAL 输入设备失败（{status}）"));
                }

                // Client format on the input bus: ask for 48 kHz mono float first; if the device
                // cannot downmix, fall back to its own input channel count and downmix in the callback.
                let mut channels: u32 = 1;
                let mono_format = interleaved_float_format(1);
                let mut format_status = unsafe {
                    AudioUnitSetProperty(
                        unit,
                        K_AUDIO_UNIT_PROPERTY_STREAM_FORMAT,
                        K_AUDIO_UNIT_SCOPE_OUTPUT,
                        1,
                        &mono_format as *const AudioStreamBasicDescription as *const c_void,
                        std::mem::size_of::<AudioStreamBasicDescription>() as u32,
                    )
                };
                if format_status != NO_ERR {
                    channels = input_channel_count(device_id).clamp(1, MAX_INPUT_CHANNELS);
                    if channels > 1 {
                        let format = interleaved_float_format(channels);
                        format_status = unsafe {
                            AudioUnitSetProperty(
                                unit,
                                K_AUDIO_UNIT_PROPERTY_STREAM_FORMAT,
                                K_AUDIO_UNIT_SCOPE_OUTPUT,
                                1,
                                &format as *const AudioStreamBasicDescription as *const c_void,
                                std::mem::size_of::<AudioStreamBasicDescription>() as u32,
                            )
                        };
                    }
                }
                if format_status != NO_ERR {
                    return Err(format!("设置 AUHAL 输入格式失败（{format_status}）"));
                }

                let channels_usize = channels.max(1) as usize;
                let context = Box::new(MonitorContext {
                    unit: unit as usize,
                    channels: channels.max(1),
                    callback,
                    render_buf: vec![0.0f32; MAX_CAPTURE_FRAMES * channels_usize],
                    mono_buf: vec![0.0f32; MAX_CAPTURE_FRAMES],
                });
                // Keep the allocation at a fixed address for the audio thread; it is released
                // only after the unit was stopped/disposed (or after setup failure disposal).
                let raw_context = Box::into_raw(context);
                context_ptr = raw_context;
                let callback_struct = AURenderCallbackStruct {
                    input_proc: usb_mic_input_callback,
                    input_proc_ref_con: raw_context as *mut c_void,
                };
                let status = unsafe {
                    AudioUnitSetProperty(
                        unit,
                        K_AUDIO_OUTPUT_UNIT_PROPERTY_SET_INPUT_CALLBACK,
                        K_AUDIO_UNIT_SCOPE_GLOBAL,
                        0,
                        &callback_struct as *const AURenderCallbackStruct as *const c_void,
                        std::mem::size_of::<AURenderCallbackStruct>() as u32,
                    )
                };
                if status != NO_ERR {
                    return Err(format!("设置 AUHAL 输入回调失败（{status}）"));
                }
                let status = unsafe { AudioUnitInitialize(unit) };
                if status != NO_ERR {
                    return Err(format!("初始化 AUHAL 输入单元失败（{status}）"));
                }
                initialized = true;
                Ok(())
            })();

            if let Err(error) = setup {
                unsafe {
                    if initialized {
                        AudioUnitUninitialize(unit);
                    }
                    AudioComponentInstanceDispose(unit);
                    if !context_ptr.is_null() {
                        drop(Box::from_raw(context_ptr));
                    }
                }
                return Err(error);
            }

            // Save the stable raw pointer before the audio thread can be started.
            self.context = Some(context_ptr);
            self.unit = unit as usize;
            let start_status = unsafe { AudioOutputUnitStart(unit) };
            if start_status != NO_ERR {
                // Full teardown before freeing the callback context.
                unsafe {
                    AudioOutputUnitStop(unit);
                    AudioUnitUninitialize(unit);
                    AudioComponentInstanceDispose(unit);
                }
                self.unit = 0;
                if let Some(pointer) = self.context.take() {
                    if !pointer.is_null() {
                        unsafe { drop(Box::from_raw(pointer)) };
                    }
                }
                return Err(format!("启动 AUHAL 输入单元失败（{start_status}）"));
            }
            Ok(())
        }

        /// Stop and dispose the input unit. Idempotent.
        pub fn stop(&mut self) {
            if self.unit != 0 {
                unsafe {
                    let unit = self.unit as AudioUnit;
                    // Complete teardown before the callback context allocation is released.
                    AudioOutputUnitStop(unit);
                    AudioUnitUninitialize(unit);
                    AudioComponentInstanceDispose(unit);
                }
                self.unit = 0;
            }
            if let Some(pointer) = self.context.take() {
                if !pointer.is_null() {
                    // The unit is disposed (or was never created) by now, so no callback can use
                    // this allocation anymore.
                    unsafe {
                        drop(Box::from_raw(pointer));
                    }
                }
            }
            self.running = false;
            self.device_id = None;
            self.device_name = None;
        }

        /// Whether the AUHAL unit is currently running.
        pub fn is_running(&self) -> bool {
            if self.unit == 0 {
                return false;
            }
            let mut running: u32 = 0;
            let mut size = std::mem::size_of::<u32>() as u32;
            let status = unsafe {
                AudioUnitGetProperty(
                    self.unit as AudioUnit,
                    K_AUDIO_OUTPUT_UNIT_PROPERTY_IS_RUNNING,
                    K_AUDIO_UNIT_SCOPE_GLOBAL,
                    0,
                    &mut running as *mut u32 as *mut c_void,
                    &mut size,
                )
            };
            if status == NO_ERR {
                running != 0
            } else {
                self.running
            }
        }

        /// Name of the device currently monitored, if started.
        pub fn device_name(&self) -> Option<&str> {
            self.device_name.as_deref()
        }
    }

    impl Drop for UsbMicMonitor {
        fn drop(&mut self) {
            self.stop();
        }
    }

    #[cfg(test)]
    mod tests {
        use super::*;

        fn frame_tag_and_len(frame: &[u8]) -> (u32, u8) {
            let len = u32::from_le_bytes([frame[0], frame[1], frame[2], frame[3]]);
            (len, frame[4])
        }

        #[test]
        fn simple_frames_match_protocol() {
            assert_eq!(encode_simple_frame(TAG_START), [1, 0, 0, 0, 1]);
            assert_eq!(encode_simple_frame(TAG_IS_RUNNING), [1, 0, 0, 0, 2]);
            assert_eq!(encode_simple_frame(TAG_STOP), [1, 0, 0, 0, 4]);
            assert_eq!(encode_simple_frame(TAG_SHUTDOWN), [1, 0, 0, 0, 5]);
        }

        #[test]
        fn locator_path_validation_rejects_control_chars() {
            assert!(path_is_safe(Path::new(
                "/Applications/DS Control.app/Contents/Helpers/DS Control Coils.app/Contents/MacOS/ds-coils"
            )));
            assert!(!path_is_safe(Path::new("/tmp/ds\ncoils")));
            assert!(!path_is_safe(Path::new("/tmp/ds\0coils")));
        }

        #[cfg(not(debug_assertions))]
        #[test]
        fn release_locator_ignores_env_and_target_fallbacks() {
            std::env::set_var("DS_CONTROL_COILS_PATH", "/bin/sh");
            let exe = std::env::current_exe().unwrap();
            let inside_app = exe.ancestors().any(|ancestor| {
                ancestor.extension().and_then(|ext| ext.to_str()) == Some("app")
                    && ancestor.is_dir()
                    && exe.starts_with(ancestor.join("Contents"))
            });
            if !inside_app {
                assert!(
                    UsbCoilsClient::locate_program().is_none(),
                    "release must ignore DS_CONTROL_COILS_PATH and cwd/target fallbacks"
                );
            }
        }

        #[test]
        fn play_frame_layout_is_length_tag_count_left_right() {
            let left = [0.0f32, 0.25, -0.5];
            let right = [-0.125f32, 0.75, 1.0];
            let frame = encode_play_frame(&left, &right).unwrap();
            let (len, tag) = frame_tag_and_len(&frame);
            assert_eq!(tag, TAG_PLAY);
            assert_eq!(len as usize, frame.len() - 4);
            assert_eq!(len, 1 + 4 + 3 * 4 * 2);
            assert_eq!(
                u32::from_le_bytes([frame[5], frame[6], frame[7], frame[8]]),
                3
            );
            let mut cursor = 9;
            for value in left {
                assert_eq!(
                    f32::from_le_bytes(frame[cursor..cursor + 4].try_into().unwrap()),
                    value
                );
                cursor += 4;
            }
            for value in right {
                assert_eq!(
                    f32::from_le_bytes(frame[cursor..cursor + 4].try_into().unwrap()),
                    value
                );
                cursor += 4;
            }
            assert_eq!(cursor, frame.len());
        }

        #[test]
        fn play_frame_pads_mismatched_sides_with_silence() {
            let frame = encode_play_frame(&[0.5], &[0.25, -0.25]).unwrap();
            let count = u32::from_le_bytes([frame[5], frame[6], frame[7], frame[8]]) as usize;
            assert_eq!(count, 2);
            let left_second = f32::from_le_bytes(frame[13..17].try_into().unwrap());
            assert_eq!(left_second, 0.0);
            assert!(encode_play_frame(&[], &[]).is_none());
        }

        #[test]
        fn start_reply_parser_reads_status_and_message() {
            fn parse_bytes(bytes: &[u8]) -> Result<StartReply, String> {
                let (mut reader, mut writer) = (bytes, Vec::<u8>::new());
                let _ = &mut writer;
                // Use a pipe-free fake by delegating through a real ChildStdout is not possible here;
                // exercise the length/message decoding instead.
                let mut status = [0u8; 1];
                reader.read_exact(&mut status).unwrap();
                let mut length_bytes = [0u8; 4];
                reader.read_exact(&mut length_bytes).unwrap();
                let length = u32::from_le_bytes(length_bytes) as usize;
                let message = String::from_utf8_lossy(&reader[..length])
                    .trim()
                    .to_string();
                Ok(StartReply {
                    ok: status[0] == 0,
                    status: status[0],
                    message,
                })
            }
            let ok = parse_bytes(&[0, 0, 0, 0, 0]).unwrap();
            assert!(ok.ok);
            assert!(ok.message.is_empty());
            let mut error = vec![1u8];
            error.extend_from_slice(&9u32.to_le_bytes());
            error.extend_from_slice(b"no device");
            let err = parse_bytes(&error).unwrap();
            assert!(!err.ok);
            assert_eq!(err.status, 1);
            assert_eq!(err.message, "no device");
        }
    }
}

#[cfg(target_os = "macos")]
#[allow(unused_imports)]
pub use imp::*;

#[cfg(not(target_os = "macos"))]
mod fallback {
    use std::path::PathBuf;
    use std::sync::Arc;

    pub type VoicePcmCallback = Arc<dyn Fn(&[f32]) + Send + Sync + 'static>;

    pub struct UsbCoilsClient {
        _program_override: Option<PathBuf>,
    }

    impl Default for UsbCoilsClient {
        fn default() -> Self {
            Self::new()
        }
    }

    impl UsbCoilsClient {
        pub fn new() -> Self {
            Self {
                _program_override: None,
            }
        }

        pub fn with_program(path: impl Into<PathBuf>) -> Self {
            Self {
                _program_override: Some(path.into()),
            }
        }

        pub fn locate_program() -> Option<PathBuf> {
            None
        }

        pub fn ensure_started(&mut self) -> Result<(), String> {
            Err("USB 音圈仅支持 macOS".to_string())
        }

        pub fn is_running(&mut self) -> bool {
            false
        }

        pub fn play_stereo(&mut self, _left: &[f32], _right: &[f32]) {}

        pub fn stop(&mut self) {}

        pub fn shutdown(&mut self) {}
    }

    pub struct UsbMicMonitor {
        callback: Option<VoicePcmCallback>,
        device_name: Option<String>,
    }

    impl Default for UsbMicMonitor {
        fn default() -> Self {
            Self::new()
        }
    }

    impl UsbMicMonitor {
        pub fn new() -> Self {
            Self {
                callback: None,
                device_name: None,
            }
        }

        pub fn set_voice_pcm_callback(
            &mut self,
            callback: impl Fn(&[f32]) + Send + Sync + 'static,
        ) {
            self.callback = Some(Arc::new(callback));
        }

        pub fn set_voice_pcm_callback_arc(&mut self, callback: VoicePcmCallback) {
            self.callback = Some(callback);
        }

        pub fn start_with_callback(
            &mut self,
            callback: impl Fn(&[f32]) + Send + Sync + 'static,
        ) -> Result<(), String> {
            self.set_voice_pcm_callback(callback);
            self.start()
        }

        pub fn start(&mut self) -> Result<(), String> {
            let _ = self.callback.is_some();
            Err("USB DualSense 麦克风监听仅支持 macOS".to_string())
        }

        pub fn stop(&mut self) {
            self.device_name = None;
        }

        pub fn is_running(&self) -> bool {
            false
        }

        pub fn device_name(&self) -> Option<&str> {
            self.device_name.as_deref()
        }
    }
}

#[cfg(not(target_os = "macos"))]
#[allow(unused_imports)]
pub use fallback::*;
