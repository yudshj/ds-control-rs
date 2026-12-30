//! CoreAudio AUHAL output for the DualSense's USB voice coils, written directly against the
//! CoreAudio / AudioToolbox / CoreFoundation C APIs (no AVAudioEngine, no default-device access).
//!
//! Measured facts about the USB DualSense output device on macOS:
//!   * four output channels at 48 kHz;
//!   * channels 1/2 (indices 0/1) go to the headphone jack / built-in speaker;
//!   * channels 3/4 (indices 2/3) drive the left / right voice coils.
//!
//! `kAudioOutputUnitProperty_CurrentDevice` is set to the USB DualSense device *before*
//! initialisation, so the system default output device is never opened; changing the default
//! output therefore cannot pull the coils to another device.

use std::ffi::{c_char, c_void, CStr};
use std::ptr;
use std::sync::Arc;

use ds_core::haptic::HapticMixer;
use parking_lot::Mutex;

use super::reclaim;

pub type OsStatus = i32;
pub type AudioObjectId = u32;
pub type AudioUnit = *mut c_void;
pub type AudioComponent = *mut c_void;

const NO_ERR: OsStatus = 0;
const AUDIO_OBJECT_SYSTEM_OBJECT: AudioObjectId = 1;

const fn fourcc(code: &[u8; 4]) -> u32 {
    u32::from_be_bytes(*code)
}

// CoreAudio object / device properties (AudioHardwareBase.h, AudioHardware.h).
const K_AUDIO_HARDWARE_PROPERTY_DEVICES: u32 = fourcc(b"dev#");
const K_AUDIO_OBJECT_PROPERTY_SCOPE_GLOBAL: u32 = fourcc(b"glob");
const K_AUDIO_OBJECT_PROPERTY_SCOPE_OUTPUT: u32 = fourcc(b"outp");
const K_AUDIO_OBJECT_PROPERTY_ELEMENT_MAIN: u32 = 0;
const K_AUDIO_OBJECT_PROPERTY_NAME: u32 = fourcc(b"lnam");
const K_AUDIO_DEVICE_PROPERTY_DEVICE_IS_ALIVE: u32 = fourcc(b"livn");
const K_AUDIO_DEVICE_PROPERTY_NOMINAL_SAMPLE_RATE: u32 = fourcc(b"nsrt");
const K_AUDIO_DEVICE_PROPERTY_STREAM_CONFIGURATION: u32 = fourcc(b"slay");

// Audio unit / HAL output unit constants (AUComponent.h, AudioUnitProperties.h).
const K_AUDIO_UNIT_TYPE_OUTPUT: u32 = fourcc(b"auou");
const K_AUDIO_UNIT_SUBTYPE_HAL_OUTPUT: u32 = fourcc(b"ahal");
const K_AUDIO_UNIT_MANUFACTURER_APPLE: u32 = fourcc(b"appl");
const K_AUDIO_UNIT_PROPERTY_STREAM_FORMAT: u32 = 8;
const K_AUDIO_UNIT_PROPERTY_SET_RENDER_CALLBACK: u32 = 23;
const K_AUDIO_OUTPUT_UNIT_PROPERTY_CURRENT_DEVICE: u32 = 2000;
const K_AUDIO_OUTPUT_UNIT_PROPERTY_IS_RUNNING: u32 = 2001;
const K_AUDIO_UNIT_SCOPE_GLOBAL: u32 = 0;
const K_AUDIO_UNIT_SCOPE_INPUT: u32 = 1;

// Audio format (CoreAudioBaseTypes.h).
const K_AUDIO_FORMAT_LINEAR_PCM: u32 = fourcc(b"lpcm");
const K_AUDIO_FORMAT_FLAG_IS_FLOAT: u32 = 1 << 0;
const K_AUDIO_FORMAT_FLAG_IS_PACKED: u32 = 1 << 3;
const K_AUDIO_FORMAT_FLAG_IS_NON_INTERLEAVED: u32 = 1 << 5;

const K_CF_STRING_ENCODING_UTF8: u32 = 0x0800_0100;

const TARGET_CHANNELS: u32 = 4;
/// The voice coils are rendered from the 48 kHz HapticMixer. The USB DualSense also runs at 48 kHz;
/// AUHAL handles conversion if a device ever advertises another nominal rate.
const TARGET_SAMPLE_RATE: f64 = 48_000.0;
const COIL_LEFT_CHANNEL: usize = 2;
const COIL_RIGHT_CHANNEL: usize = 3;

#[repr(C)]
#[derive(Clone, Copy)]
struct AudioObjectPropertyAddress {
    m_selector: u32,
    m_scope: u32,
    m_element: u32,
}

impl AudioObjectPropertyAddress {
    const fn new(selector: u32, scope: u32) -> Self {
        Self {
            m_selector: selector,
            m_scope: scope,
            m_element: K_AUDIO_OBJECT_PROPERTY_ELEMENT_MAIN,
        }
    }
}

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

type RenderCallback = extern "C" fn(
    in_ref_con: *mut c_void,
    io_action_flags: *mut u32,
    in_time_stamp: *const c_void,
    in_bus_number: u32,
    in_number_frames: u32,
    io_data: *mut AudioBufferList,
) -> OsStatus;

#[repr(C)]
struct AURenderCallbackStruct {
    input_proc: RenderCallback,
    input_proc_ref_con: *mut c_void,
}

#[link(name = "CoreAudio", kind = "framework")]
extern "C" {
    fn AudioObjectGetPropertyDataSize(
        in_object_id: AudioObjectId,
        in_address: *const AudioObjectPropertyAddress,
        in_qualifier_data_size: u32,
        in_qualifier_data: *const c_void,
        out_data_size: *mut u32,
    ) -> OsStatus;
    fn AudioObjectGetPropertyData(
        in_object_id: AudioObjectId,
        in_address: *const AudioObjectPropertyAddress,
        in_qualifier_data_size: u32,
        in_qualifier_data: *const c_void,
        io_data_size: *mut u32,
        out_data: *mut c_void,
    ) -> OsStatus;
}

#[link(name = "AudioToolbox", kind = "framework")]
extern "C" {
    fn AudioComponentFindNext(
        in_component: AudioComponent,
        in_desc: *const AudioComponentDescription,
    ) -> AudioComponent;
    fn AudioComponentInstanceNew(
        in_component: AudioComponent,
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
}

#[link(name = "CoreFoundation", kind = "framework")]
extern "C" {
    fn CFStringGetLength(the_string: *const c_void) -> isize;
    fn CFStringGetMaximumSizeForEncoding(length: isize, encoding: u32) -> isize;
    fn CFStringGetCString(
        the_string: *const c_void,
        buffer: *mut c_char,
        buffer_size: isize,
        encoding: u32,
    ) -> u8;
    fn CFRelease(cf: *const c_void);
}

// MARK: - Device queries

fn all_devices() -> Vec<AudioObjectId> {
    let address = AudioObjectPropertyAddress::new(
        K_AUDIO_HARDWARE_PROPERTY_DEVICES,
        K_AUDIO_OBJECT_PROPERTY_SCOPE_GLOBAL,
    );
    let mut size: u32 = 0;
    let status = unsafe {
        AudioObjectGetPropertyDataSize(
            AUDIO_OBJECT_SYSTEM_OBJECT,
            &address,
            0,
            ptr::null(),
            &mut size,
        )
    };
    if status != NO_ERR
        || size == 0
        || !size.is_multiple_of(std::mem::size_of::<AudioObjectId>() as u32)
    {
        return Vec::new();
    }
    let count = size as usize / std::mem::size_of::<AudioObjectId>();
    let mut ids = vec![0 as AudioObjectId; count];
    let mut io_size = size;
    let status = unsafe {
        AudioObjectGetPropertyData(
            AUDIO_OBJECT_SYSTEM_OBJECT,
            &address,
            0,
            ptr::null(),
            &mut io_size,
            ids.as_mut_ptr() as *mut c_void,
        )
    };
    if status != NO_ERR {
        return Vec::new();
    }
    let read = (io_size as usize / std::mem::size_of::<AudioObjectId>()).min(count);
    ids.truncate(read);
    ids
}

fn cfstring_to_string(value: *const c_void) -> String {
    if value.is_null() {
        return String::new();
    }
    unsafe {
        let length = CFStringGetLength(value);
        if length <= 0 {
            return String::new();
        }
        let max_bytes = CFStringGetMaximumSizeForEncoding(length, K_CF_STRING_ENCODING_UTF8);
        if max_bytes <= 0 || max_bytes > (1 << 20) {
            return String::new();
        }
        let mut buffer = vec![0u8; max_bytes as usize + 1];
        let ok = CFStringGetCString(
            value,
            buffer.as_mut_ptr() as *mut c_char,
            buffer.len() as isize,
            K_CF_STRING_ENCODING_UTF8,
        );
        if ok == 0 {
            return String::new();
        }
        let text = CStr::from_ptr(buffer.as_ptr() as *const c_char);
        text.to_string_lossy().into_owned()
    }
}

fn device_name(id: AudioObjectId) -> String {
    let address = AudioObjectPropertyAddress::new(
        K_AUDIO_OBJECT_PROPERTY_NAME,
        K_AUDIO_OBJECT_PROPERTY_SCOPE_GLOBAL,
    );
    let mut value: *mut c_void = ptr::null_mut();
    let mut size = std::mem::size_of::<*mut c_void>() as u32;
    let status = unsafe {
        AudioObjectGetPropertyData(
            id,
            &address,
            0,
            ptr::null(),
            &mut size,
            &mut value as *mut _ as *mut c_void,
        )
    };
    if status != NO_ERR || value.is_null() {
        return String::new();
    }
    // CoreAudio returns a +1 CFStringRef; release it after converting.
    let name = cfstring_to_string(value as *const c_void);
    unsafe { CFRelease(value as *const c_void) };
    name
}

fn output_channels(id: AudioObjectId) -> usize {
    let address = AudioObjectPropertyAddress::new(
        K_AUDIO_DEVICE_PROPERTY_STREAM_CONFIGURATION,
        K_AUDIO_OBJECT_PROPERTY_SCOPE_OUTPUT,
    );
    let mut size: u32 = 0;
    let status = unsafe { AudioObjectGetPropertyDataSize(id, &address, 0, ptr::null(), &mut size) };
    if status != NO_ERR || size < std::mem::size_of::<u32>() as u32 {
        return 0;
    }
    // AudioBufferList carries a pointer, so use 8-byte-aligned storage for CoreAudio to fill.
    let words = (size as usize).div_ceil(std::mem::size_of::<u64>());
    let mut storage = vec![0u64; words];
    let mut io_size = size;
    let status = unsafe {
        AudioObjectGetPropertyData(
            id,
            &address,
            0,
            ptr::null(),
            &mut io_size,
            storage.as_mut_ptr() as *mut c_void,
        )
    };
    if status != NO_ERR || io_size < std::mem::size_of::<u32>() as u32 {
        return 0;
    }
    unsafe {
        let list = storage.as_ptr() as *const AudioBufferList;
        let number = (*list).m_number_buffers as usize;
        if number == 0 || number > 256 {
            return 0;
        }
        let first_ptr = ptr::addr_of!((*list).m_buffers) as *const AudioBuffer;
        let offset = first_ptr as usize - list as usize;
        let available =
            (io_size as usize).saturating_sub(offset) / std::mem::size_of::<AudioBuffer>();
        let count = number.min(available);
        if count == 0 {
            return 0;
        }
        let buffers = std::slice::from_raw_parts(first_ptr, count);
        buffers
            .iter()
            .map(|buffer| buffer.m_number_channels as usize)
            .sum()
    }
}

fn device_alive(id: AudioObjectId) -> bool {
    let address = AudioObjectPropertyAddress::new(
        K_AUDIO_DEVICE_PROPERTY_DEVICE_IS_ALIVE,
        K_AUDIO_OBJECT_PROPERTY_SCOPE_GLOBAL,
    );
    let mut alive: u32 = 0;
    let mut size = std::mem::size_of::<u32>() as u32;
    let status = unsafe {
        AudioObjectGetPropertyData(
            id,
            &address,
            0,
            ptr::null(),
            &mut size,
            &mut alive as *mut _ as *mut c_void,
        )
    };
    status == NO_ERR && alive != 0
}

fn nominal_sample_rate(id: AudioObjectId) -> Option<f64> {
    let address = AudioObjectPropertyAddress::new(
        K_AUDIO_DEVICE_PROPERTY_NOMINAL_SAMPLE_RATE,
        K_AUDIO_OBJECT_PROPERTY_SCOPE_GLOBAL,
    );
    let mut rate: f64 = 0.0;
    let mut size = std::mem::size_of::<f64>() as u32;
    let status = unsafe {
        AudioObjectGetPropertyData(
            id,
            &address,
            0,
            ptr::null(),
            &mut size,
            &mut rate as *mut _ as *mut c_void,
        )
    };
    if status == NO_ERR
        && size as usize >= std::mem::size_of::<f64>()
        && rate.is_finite()
        && rate > 0.0
    {
        Some(rate)
    } else {
        None
    }
}

/// A CoreAudio output device whose name contains "dualsense" (case-insensitive) and that exposes
/// at least four output channels. Only USB connections expose the voice coils this way.
fn find_dualsense_output() -> Option<AudioObjectId> {
    all_devices().into_iter().find(|&id| {
        device_name(id).to_lowercase().contains("dualsense") && output_channels(id) >= 4
    })
}

// MARK: - Render callback

/// AUHAL render callback. Wraps the whole body in `catch_unwind` so a Rust panic can never unwind
/// across the C callback boundary (undefined behaviour). It never blocks: the mixer is acquired
/// with `try_lock`; when the main thread is mid-update the already-zeroed buffers simply stay
/// silent for this period. Allocations freed by `HapticMixer::render_into` when it retires
/// finished clips are deferred to the main loop by [`reclaim`] so no `free` runs on this thread.
extern "C" fn render_callback(
    in_ref_con: *mut c_void,
    io_action_flags: *mut u32,
    in_time_stamp: *const c_void,
    in_bus_number: u32,
    in_number_frames: u32,
    io_data: *mut AudioBufferList,
) -> OsStatus {
    let _ = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        render_callback_inner(
            in_ref_con,
            io_action_flags,
            in_time_stamp,
            in_bus_number,
            in_number_frames,
            io_data,
        );
    }));
    NO_ERR
}

/// Real-time body of [`render_callback`]. Zeroes every channel (1/2 stay silent), then renders
/// only the left and right voice-coil buffers (channels 3/4, indices 2/3) from the shared
/// HapticMixer. Every early return leaves the output buffers silent.
#[inline]
fn render_callback_inner(
    in_ref_con: *mut c_void,
    _io_action_flags: *mut u32,
    _in_time_stamp: *const c_void,
    _in_bus_number: u32,
    in_number_frames: u32,
    io_data: *mut AudioBufferList,
) {
    if io_data.is_null() {
        return;
    }
    unsafe {
        let count = (*io_data).m_number_buffers as usize;
        if count == 0 || count > 64 {
            return;
        }
        // AudioBufferList's buffers are a variable-length array immediately after mNumberBuffers.
        let buffers_ptr = ptr::addr_of_mut!((*io_data).m_buffers) as *mut AudioBuffer;
        let buffers = std::slice::from_raw_parts_mut(buffers_ptr, count);
        for buffer in buffers.iter_mut() {
            if !buffer.m_data.is_null() && buffer.m_data_byte_size > 0 {
                ptr::write_bytes(
                    buffer.m_data as *mut u8,
                    0,
                    buffer.m_data_byte_size as usize,
                );
            }
        }
        if count <= COIL_RIGHT_CHANNEL || in_ref_con.is_null() || in_number_frames == 0 {
            return;
        }
        let left_ptr = buffers[COIL_LEFT_CHANNEL].m_data;
        let right_ptr = buffers[COIL_RIGHT_CHANNEL].m_data;
        if left_ptr.is_null() || right_ptr.is_null() {
            return;
        }
        let frame_bytes = std::mem::size_of::<f32>();
        let left_len = (in_number_frames as usize)
            .min(buffers[COIL_LEFT_CHANNEL].m_data_byte_size as usize / frame_bytes);
        let right_len = (in_number_frames as usize)
            .min(buffers[COIL_RIGHT_CHANNEL].m_data_byte_size as usize / frame_bytes);
        let frames = left_len.min(right_len);
        if frames == 0 {
            return;
        }
        let left = std::slice::from_raw_parts_mut(left_ptr as *mut f32, frames);
        let right = std::slice::from_raw_parts_mut(right_ptr as *mut f32, frames);
        let mixer = &*(in_ref_con as *const Mutex<HapticMixer>);
        // Never block the real-time thread: if the main thread is applying Play/Stop right now,
        // skip this period and leave silence (buffers were zeroed above).
        let Some(mut guard) = mixer.try_lock() else {
            return;
        };
        // Mark this thread as the audio render thread so the allocator defers frees made by
        // `render_into` (finished clip Vecs) to the main loop.
        let _audio_scope = reclaim::AudioCallbackScope::enter();
        guard.render_into(left, right);
    }
}

// MARK: - Output

/// Owns the AUHAL output unit bound to the USB DualSense. `mixer` is shared with the protocol
/// thread; its `Arc` allocation address is stable and is passed to the render callback as
/// `inRefCon`. `stop()` stops/uninitializes/disposes the unit before the `Arc` can be dropped, so
/// the callback can never observe a dead pointer.
pub struct VoiceCoilOutput {
    unit: Option<AudioUnit>,
    device_id: Option<AudioObjectId>,
    device_sample_rate: f64,
    mixer: Arc<Mutex<HapticMixer>>,
}

impl VoiceCoilOutput {
    pub fn new(mixer: Arc<Mutex<HapticMixer>>) -> Self {
        Self {
            unit: None,
            device_id: None,
            device_sample_rate: 0.0,
            mixer,
        }
    }

    /// Find the USB DualSense, create an AUHAL output unit bound to it (before initialisation, so
    /// the default output device is never opened), configure 4-ch Float32 non-interleaved 48 kHz,
    /// attach the render callback and start. An already running unit is stopped first.
    pub fn start(&mut self) -> Result<(), String> {
        self.stop();

        let device = match find_dualsense_output() {
            Some(device) => device,
            None => {
                // Give a specific reason when a DualSense is present over Bluetooth or lacks coils.
                let named = all_devices()
                    .into_iter()
                    .find(|&id| device_name(id).to_lowercase().contains("dualsense"));
                return Err(match named {
                    Some(id) => format!(
                        "DualSense output has only {} output channels; need at least 4 (USB connection required)",
                        output_channels(id)
                    ),
                    None => "no DualSense output device found (connect the controller over USB)"
                        .to_string(),
                });
            }
        };
        let channels = output_channels(device);
        if channels < TARGET_CHANNELS as usize {
            return Err(format!(
                "DualSense output has {channels} output channels; need at least {TARGET_CHANNELS}"
            ));
        }
        let device_rate = nominal_sample_rate(device)
            .ok_or_else(|| "cannot read the DualSense output sample rate".to_string())?;

        let description = AudioComponentDescription {
            component_type: K_AUDIO_UNIT_TYPE_OUTPUT,
            component_sub_type: K_AUDIO_UNIT_SUBTYPE_HAL_OUTPUT,
            component_manufacturer: K_AUDIO_UNIT_MANUFACTURER_APPLE,
            component_flags: 0,
            component_flags_mask: 0,
        };
        let component = unsafe { AudioComponentFindNext(ptr::null_mut(), &description) };
        if component.is_null() {
            return Err("the HALOutput audio unit is unavailable".to_string());
        }
        let mut unit: AudioUnit = ptr::null_mut();
        let status = unsafe { AudioComponentInstanceNew(component, &mut unit) };
        if status != NO_ERR || unit.is_null() {
            return Err(format!(
                "AudioComponentInstanceNew failed (OSStatus {status})"
            ));
        }

        // `inRefCon` points at the Arc's heap allocation (the Mutex<HapticMixer>), not at `self`,
        // so moving this struct cannot invalidate it. `self.mixer` keeps the allocation alive and
        // stop() disposes the unit before the Arc is dropped.
        let mixer_mutex_ptr = Arc::as_ptr(&self.mixer) as *mut c_void;

        let setup = (|| -> Result<(), String> {
            // Bind the USB device before initialising: the system default output device is never touched.
            let device_id = device;
            let status = unsafe {
                AudioUnitSetProperty(
                    unit,
                    K_AUDIO_OUTPUT_UNIT_PROPERTY_CURRENT_DEVICE,
                    K_AUDIO_UNIT_SCOPE_GLOBAL,
                    0,
                    &device_id as *const _ as *const c_void,
                    std::mem::size_of::<AudioObjectId>() as u32,
                )
            };
            if status != NO_ERR {
                return Err(format!(
                    "AudioUnitSetProperty(CurrentDevice) failed (OSStatus {status})"
                ));
            }

            // Four channels, Float32, packed, non-interleaved, 48 kHz. One AudioBuffer per channel.
            let format = AudioStreamBasicDescription {
                m_sample_rate: TARGET_SAMPLE_RATE,
                m_format_id: K_AUDIO_FORMAT_LINEAR_PCM,
                m_format_flags: K_AUDIO_FORMAT_FLAG_IS_FLOAT
                    | K_AUDIO_FORMAT_FLAG_IS_PACKED
                    | K_AUDIO_FORMAT_FLAG_IS_NON_INTERLEAVED,
                m_bytes_per_packet: 4,
                m_frames_per_packet: 1,
                m_bytes_per_frame: 4,
                m_channels_per_frame: TARGET_CHANNELS,
                m_bits_per_channel: 32,
                m_reserved: 0,
            };
            let status = unsafe {
                AudioUnitSetProperty(
                    unit,
                    K_AUDIO_UNIT_PROPERTY_STREAM_FORMAT,
                    K_AUDIO_UNIT_SCOPE_INPUT,
                    0,
                    &format as *const _ as *const c_void,
                    std::mem::size_of::<AudioStreamBasicDescription>() as u32,
                )
            };
            if status != NO_ERR {
                return Err(format!(
                    "AudioUnitSetProperty(StreamFormat) failed (OSStatus {status})"
                ));
            }

            let callback = AURenderCallbackStruct {
                input_proc: render_callback,
                input_proc_ref_con: mixer_mutex_ptr,
            };
            let status = unsafe {
                AudioUnitSetProperty(
                    unit,
                    K_AUDIO_UNIT_PROPERTY_SET_RENDER_CALLBACK,
                    K_AUDIO_UNIT_SCOPE_INPUT,
                    0,
                    &callback as *const _ as *const c_void,
                    std::mem::size_of::<AURenderCallbackStruct>() as u32,
                )
            };
            if status != NO_ERR {
                return Err(format!(
                    "AudioUnitSetProperty(SetRenderCallback) failed (OSStatus {status})"
                ));
            }

            let status = unsafe { AudioUnitInitialize(unit) };
            if status != NO_ERR {
                return Err(format!("AudioUnitInitialize failed (OSStatus {status})"));
            }
            let status = unsafe { AudioOutputUnitStart(unit) };
            if status != NO_ERR {
                return Err(format!("AudioOutputUnitStart failed (OSStatus {status})"));
            }
            Ok(())
        })();

        if let Err(error) = setup {
            unsafe {
                AudioOutputUnitStop(unit);
                AudioUnitUninitialize(unit);
                AudioComponentInstanceDispose(unit);
            }
            return Err(error);
        }

        self.unit = Some(unit);
        self.device_id = Some(device);
        self.device_sample_rate = device_rate;
        Ok(())
    }

    pub fn stop(&mut self) {
        if let Some(unit) = self.unit.take() {
            unsafe {
                AudioOutputUnitStop(unit);
                AudioUnitUninitialize(unit);
                AudioComponentInstanceDispose(unit);
            }
        }
        self.device_id = None;
        self.device_sample_rate = 0.0;
    }

    /// Device still alive, its nominal sample rate unchanged, and the audio unit still running.
    pub fn is_running(&self) -> bool {
        let (Some(unit), Some(device)) = (self.unit, self.device_id) else {
            return false;
        };
        if !device_alive(device) {
            return false;
        }
        match nominal_sample_rate(device) {
            Some(rate) if rate == self.device_sample_rate => {}
            _ => return false,
        }
        let mut running: u32 = 0;
        let mut size = std::mem::size_of::<u32>() as u32;
        let status = unsafe {
            AudioUnitGetProperty(
                unit,
                K_AUDIO_OUTPUT_UNIT_PROPERTY_IS_RUNNING,
                K_AUDIO_UNIT_SCOPE_GLOBAL,
                0,
                &mut running as *mut _ as *mut c_void,
                &mut size,
            )
        };
        status == NO_ERR && running != 0
    }
}

impl Drop for VoiceCoilOutput {
    fn drop(&mut self) {
        self.stop();
    }
}
