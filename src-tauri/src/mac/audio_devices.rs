//! CoreAudio input-device queries and the temporary default-input pin for macOS.
//!
//! Everything here talks to CoreAudio's C API directly (no `coreaudio-sys` dependency) and follows
//! upstream `Sources/PlatformMac/MacDefaultInputPin.swift`:
//!
//! * [`list_input_devices`] / [`default_input_device`] enumerate devices with at least one input
//!   channel and expose their `AudioDeviceID`, persistent UID and display name.
//! * [`find_dualsense_mic`] prefers the HAL plug-in's virtual microphone
//!   (`com.hanyd.ds-control.audio.microphone`) and otherwise looks for a physical DualSense input.
//! * [`active_input_client_names`] uses the macOS 14+ process object properties
//!   (`kAudioHardwarePropertyProcessObjectList` + `kAudioProcessPropertyIsRunningInput` +
//!   `kAudioProcessPropertyPID`) and resolves each PID through `proc_name` / `proc_pidpath`, so the
//!   `MicPolicyEngine` can ignore processes that merely watch the input (System Settings' Sound
//!   pane, Control Center, …).
//! * [`TemporaryInputPin`] remembers the default input before a microphone session and restores it
//!   afterwards (explicitly and on drop); it is never a permanent lock.
//!
//! All CoreAudio calls can block while `coreaudiod` is busy: run them off the main/audio thread.

#[cfg(target_os = "macos")]
mod imp {

    use std::ffi::{c_char, c_int, c_void, CStr};
    use std::path::Path;
    use std::ptr;

    /// UID of the virtual Bluetooth DualSense microphone published by the `DSControlNextAudio` HAL plug-in.
    pub const BLUETOOTH_MIC_UID: &str = "com.hanyd.ds-control.audio.microphone";
    /// UID of the virtual microphone published by earlier DS Control HAL plug-ins.
    const LEGACY_BLUETOOTH_MIC_UID: &str = "com.lunar13737.ds-control.audio.microphone";

    pub type AudioObjectId = u32;
    pub type AudioDeviceId = u32;
    pub type OsStatus = i32;

    const NO_ERR: OsStatus = 0;
    const K_AUDIO_OBJECT_SYSTEM_OBJECT: AudioObjectId = 1;
    const K_AUDIO_OBJECT_PROPERTY_SCOPE_GLOBAL: u32 = 0x676c_6f62; // 'glob'
    const K_AUDIO_OBJECT_PROPERTY_SCOPE_INPUT: u32 = 0x696e_7074; // 'inpt'
    const K_AUDIO_OBJECT_PROPERTY_ELEMENT_MAIN: u32 = 0;
    const K_AUDIO_OBJECT_PROPERTY_NAME: u32 = 0x6c6e_616d; // 'lnam'

    const K_AUDIO_HARDWARE_PROPERTY_DEVICES: u32 = 0x6465_7623; // 'dev#'
    const K_AUDIO_HARDWARE_PROPERTY_DEFAULT_INPUT_DEVICE: u32 = 0x6449_6e20; // 'dIn '
    const K_AUDIO_HARDWARE_PROPERTY_PROCESS_OBJECT_LIST: u32 = 0x7072_7323; // 'prs#'

    const K_AUDIO_PROCESS_PROPERTY_PID: u32 = 0x7070_6964; // 'ppid'
    const K_AUDIO_PROCESS_PROPERTY_DEVICES: u32 = 0x7064_7623; // 'pdv#'
    const K_AUDIO_PROCESS_PROPERTY_IS_RUNNING_INPUT: u32 = 0x7069_7269; // 'piri'

    const K_AUDIO_DEVICE_PROPERTY_STREAM_CONFIGURATION: u32 = 0x736c_6179; // 'slay'
    const K_AUDIO_DEVICE_PROPERTY_DEVICE_UID: u32 = 0x7569_6420; // 'uid '
    const K_AUDIO_AGGREGATE_DEVICE_PROPERTY_ACTIVE_SUB_DEVICE_LIST: u32 = 0x6167_7270; // 'agrp'

    const K_CF_STRING_ENCODING_UTF8: u32 = 0x0800_0100;
    const PROC_PIDPATHINFO_MAXSIZE: usize = 4096;

    #[repr(C)]
    #[derive(Clone, Copy)]
    struct AudioObjectPropertyAddress {
        m_selector: u32,
        m_scope: u32,
        m_element: u32,
    }

    impl AudioObjectPropertyAddress {
        const fn global(selector: u32) -> Self {
            Self {
                m_selector: selector,
                m_scope: K_AUDIO_OBJECT_PROPERTY_SCOPE_GLOBAL,
                m_element: K_AUDIO_OBJECT_PROPERTY_ELEMENT_MAIN,
            }
        }

        const fn scoped(selector: u32, scope: u32) -> Self {
            Self {
                m_selector: selector,
                m_scope: scope,
                m_element: K_AUDIO_OBJECT_PROPERTY_ELEMENT_MAIN,
            }
        }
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

    // CoreAudio and CoreFoundation are linked by `src-tauri/build.rs` (`-framework CoreAudio`,
    // `-framework CoreFoundation`); libproc functions live in libSystem.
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

        fn AudioObjectSetPropertyData(
            in_object_id: AudioObjectId,
            in_address: *const AudioObjectPropertyAddress,
            in_qualifier_data_size: u32,
            in_qualifier_data: *const c_void,
            in_data_size: u32,
            in_data: *const c_void,
        ) -> OsStatus;

        fn CFStringGetLength(the_string: *const c_void) -> isize;
        fn CFStringGetMaximumSizeForEncoding(length: isize, encoding: u32) -> isize;
        fn CFStringGetCString(
            the_string: *const c_void,
            buffer: *mut c_char,
            buffer_size: isize,
            encoding: u32,
        ) -> u8;
        fn CFRelease(cf: *const c_void);

        fn proc_name(pid: c_int, buffer: *mut c_void, buffer_size: u32) -> c_int;
        fn proc_pidpath(pid: c_int, buffer: *mut c_void, buffer_size: u32) -> c_int;
    }

    /// An input device as CoreAudio lists it, or the virtual input published by the HAL plug-in.
    #[derive(Debug, Clone, PartialEq, Eq, Hash)]
    pub struct AudioInputDevice {
        pub id: u32,
        pub uid: String,
        pub name: String,
    }

    // MARK: - CoreAudio property helpers

    fn get_object_ids(object: AudioObjectId, selector: u32) -> Vec<AudioObjectId> {
        get_object_ids_scoped(object, selector, K_AUDIO_OBJECT_PROPERTY_SCOPE_GLOBAL)
    }

    fn get_object_ids_scoped(
        object: AudioObjectId,
        selector: u32,
        scope: u32,
    ) -> Vec<AudioObjectId> {
        let address = AudioObjectPropertyAddress::scoped(selector, scope);
        let mut size: u32 = 0;
        let status =
            unsafe { AudioObjectGetPropertyDataSize(object, &address, 0, ptr::null(), &mut size) };
        if status != NO_ERR || size == 0 || size % std::mem::size_of::<u32>() as u32 != 0 {
            return Vec::new();
        }
        let count = size as usize / std::mem::size_of::<u32>();
        let mut ids = vec![0u32; count];
        let mut io_size = size;
        let status = unsafe {
            AudioObjectGetPropertyData(
                object,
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
        let read = (io_size as usize / std::mem::size_of::<u32>()).min(count);
        ids.truncate(read);
        ids
    }

    fn get_u32_property(object: AudioObjectId, selector: u32) -> Option<u32> {
        let address = AudioObjectPropertyAddress::global(selector);
        let mut value: u32 = 0;
        let mut size = std::mem::size_of::<u32>() as u32;
        let status = unsafe {
            AudioObjectGetPropertyData(
                object,
                &address,
                0,
                ptr::null(),
                &mut size,
                &mut value as *mut u32 as *mut c_void,
            )
        };
        if status == NO_ERR && size == std::mem::size_of::<u32>() as u32 {
            Some(value)
        } else {
            None
        }
    }

    fn cfstring_to_rust(value: *const c_void) -> String {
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
            CStr::from_ptr(buffer.as_ptr() as *const c_char)
                .to_string_lossy()
                .into_owned()
        }
    }

    fn copy_cfstring_property(object: AudioObjectId, selector: u32) -> Option<String> {
        let address = AudioObjectPropertyAddress::global(selector);
        let mut raw: *mut c_void = ptr::null_mut();
        let mut size = std::mem::size_of::<*mut c_void>() as u32;
        let status = unsafe {
            AudioObjectGetPropertyData(
                object,
                &address,
                0,
                ptr::null(),
                &mut size,
                &mut raw as *mut *mut c_void as *mut c_void,
            )
        };
        if status != NO_ERR || raw.is_null() {
            return None;
        }
        let text = cfstring_to_rust(raw);
        // CoreAudio returns a +1 retained CFStringRef.
        unsafe { CFRelease(raw) };
        if text.is_empty() {
            None
        } else {
            Some(text)
        }
    }

    /// Number of input channels on a CoreAudio device (`kAudioDevicePropertyStreamConfiguration`).
    pub(crate) fn input_channel_count(device_id: AudioDeviceId) -> u32 {
        let address = AudioObjectPropertyAddress::scoped(
            K_AUDIO_DEVICE_PROPERTY_STREAM_CONFIGURATION,
            K_AUDIO_OBJECT_PROPERTY_SCOPE_INPUT,
        );
        let mut size: u32 = 0;
        let status = unsafe {
            AudioObjectGetPropertyDataSize(device_id, &address, 0, ptr::null(), &mut size)
        };
        if status != NO_ERR || size < std::mem::size_of::<u32>() as u32 {
            return 0;
        }
        // AudioBufferList contains a pointer, so hand CoreAudio 8-byte-aligned storage.
        let words = (size as usize + std::mem::size_of::<u64>() - 1) / std::mem::size_of::<u64>();
        let mut storage = vec![0u64; words];
        let mut io_size = size;
        let status = unsafe {
            AudioObjectGetPropertyData(
                device_id,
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
            let first = ptr::addr_of!((*list).m_buffers) as *const AudioBuffer;
            let offset = first as usize - list as usize;
            let available =
                (io_size as usize).saturating_sub(offset) / std::mem::size_of::<AudioBuffer>();
            let count = number.min(available);
            if count == 0 {
                return 0;
            }
            std::slice::from_raw_parts(first, count)
                .iter()
                .map(|buffer| buffer.m_number_channels)
                .sum()
        }
    }

    fn device_info(device_id: AudioDeviceId) -> Option<AudioInputDevice> {
        if input_channel_count(device_id) == 0 {
            return None;
        }
        let name = copy_cfstring_property(device_id, K_AUDIO_OBJECT_PROPERTY_NAME)?;
        let uid = copy_cfstring_property(device_id, K_AUDIO_DEVICE_PROPERTY_DEVICE_UID)?;
        Some(AudioInputDevice {
            id: device_id,
            uid,
            name,
        })
    }

    // MARK: - Public device queries

    /// Every CoreAudio device that has at least one input channel.
    pub fn list_input_devices() -> Vec<AudioInputDevice> {
        get_object_ids(
            K_AUDIO_OBJECT_SYSTEM_OBJECT,
            K_AUDIO_HARDWARE_PROPERTY_DEVICES,
        )
        .into_iter()
        .filter_map(device_info)
        .collect()
    }

    /// The current default input device, if CoreAudio reports one and it still has input channels.
    pub fn default_input_device() -> Option<AudioInputDevice> {
        let id = current_default_input_id()?;
        if let Some(device) = device_info(id) {
            return Some(device);
        }
        // A race with device removal/channel changes: fall back to the enumeration.
        list_input_devices()
            .into_iter()
            .find(|device| device.id == id)
    }

    /// Raw `AudioDeviceID` of the current default input, or `None` when there is none.
    pub fn current_default_input_id() -> Option<AudioDeviceId> {
        let id = get_u32_property(
            K_AUDIO_OBJECT_SYSTEM_OBJECT,
            K_AUDIO_HARDWARE_PROPERTY_DEFAULT_INPUT_DEVICE,
        )?;
        (id != 0).then_some(id)
    }

    /// Set the system default input device. Returns the CoreAudio error text on failure.
    pub fn set_default_input_device(device_id: u32) -> Result<(), String> {
        if device_id == 0 {
            return Err("无效的输入设备 ID: 0".to_string());
        }
        let address =
            AudioObjectPropertyAddress::global(K_AUDIO_HARDWARE_PROPERTY_DEFAULT_INPUT_DEVICE);
        let status = unsafe {
            AudioObjectSetPropertyData(
                K_AUDIO_OBJECT_SYSTEM_OBJECT,
                &address,
                0,
                ptr::null(),
                std::mem::size_of::<u32>() as u32,
                &device_id as *const u32 as *const c_void,
            )
        };
        if status == NO_ERR {
            Ok(())
        } else {
            Err(format!(
                "设置默认输入设备 {device_id} 失败（CoreAudio 错误 {status}）"
            ))
        }
    }

    /// One input device by its current `AudioDeviceID`.
    pub fn input_device_by_id(device_id: u32) -> Option<AudioInputDevice> {
        device_info(device_id)
    }

    /// The DualSense microphone: first the HAL plug-in's virtual device by UID, then any input whose
    /// name contains `"DualSense"` (case-insensitive; a USB-connected controller).
    pub fn find_dualsense_mic() -> Option<AudioInputDevice> {
        let devices = list_input_devices();
        if let Some(device) = devices
            .iter()
            .find(|device| device.uid == BLUETOOTH_MIC_UID)
            .cloned()
        {
            return Some(device);
        }
        devices
            .into_iter()
            .find(|device| device.name.to_lowercase().contains("dualsense"))
    }

    /// Strictly the HAL plug-in's virtual Bluetooth DualSense microphone, matched by exact UID.
    pub fn find_bluetooth_mic() -> Option<AudioInputDevice> {
        list_input_devices()
            .into_iter()
            .find(|device| device.uid == BLUETOOTH_MIC_UID)
    }

    fn is_virtual_dualsense_mic_uid(uid: &str) -> bool {
        uid == BLUETOOTH_MIC_UID
            || uid == LEGACY_BLUETOOTH_MIC_UID
            || uid.contains("ds-control.audio.microphone")
            || uid.contains("DualSenseAudio")
    }

    fn is_usb_dualsense_identity(uid: &str, name: &str) -> bool {
        !is_virtual_dualsense_mic_uid(uid) && name.to_lowercase().contains("dualsense")
    }

    /// The physical USB DualSense microphone, explicitly excluding the HAL plug-in's virtual
    /// Bluetooth microphone (which is silent while the controller is on a cable).
    pub fn find_usb_dualsense_mic() -> Option<AudioInputDevice> {
        list_input_devices()
            .into_iter()
            .find(|device| is_usb_dualsense_identity(&device.uid, &device.name))
    }

    // MARK: - Active input clients (macOS 14+ process objects)

    fn decode_c_buffer(buffer: &[u8], length: c_int) -> String {
        let mut end = length.max(0) as usize;
        if end > buffer.len() {
            end = buffer.len();
        }
        let slice = &buffer[..end];
        let slice = match slice.iter().position(|&byte| byte == 0) {
            Some(index) => &slice[..index],
            None => slice,
        };
        String::from_utf8_lossy(slice).trim().to_string()
    }

    fn bundle_name_from_path(path: &str) -> Option<String> {
        let mut found: Option<String> = None;
        for component in Path::new(path).components() {
            let text = component.as_os_str().to_str()?;
            let ends_with_app = text
                .get(text.len().saturating_sub(4)..)
                .is_some_and(|suffix| suffix.eq_ignore_ascii_case(".app"));
            if text.len() > 4 && ends_with_app {
                let name = text[..text.len() - 4].trim();
                if !name.is_empty() {
                    // The innermost `.app` is the most specific bundle (nested helper apps).
                    found = Some(name.to_string());
                }
            }
        }
        found
    }

    /// Resolve one PID to the names the microphone policy can match against `excluded_processes`:
    /// the short process name from `proc_name`, the `.app` bundle name and the executable file name
    /// derived from `proc_pidpath`. Several entries may describe the same program; callers dedupe.
    fn process_display_names(pid: c_int) -> Vec<String> {
        let mut names = Vec::new();

        let mut name_buffer = [0u8; 4096];
        let name_len = unsafe {
            proc_name(
                pid,
                name_buffer.as_mut_ptr() as *mut c_void,
                name_buffer.len() as u32,
            )
        };
        if name_len > 0 {
            let text = decode_c_buffer(&name_buffer, name_len);
            if !text.is_empty() {
                names.push(text);
            }
        }

        let mut path_buffer = [0u8; PROC_PIDPATHINFO_MAXSIZE];
        let path_len = unsafe {
            proc_pidpath(
                pid,
                path_buffer.as_mut_ptr() as *mut c_void,
                path_buffer.len() as u32,
            )
        };
        if path_len > 0 {
            let path = decode_c_buffer(&path_buffer, path_len);
            if !path.is_empty() {
                if let Some(bundle) = bundle_name_from_path(&path) {
                    names.push(bundle);
                }
                if let Some(file) = Path::new(&path)
                    .file_name()
                    .and_then(|value| value.to_str())
                {
                    let file = file.trim();
                    if !file.is_empty() {
                        names.push(file.to_string());
                    }
                }
            }
        }

        names
    }

    /// Names of every process currently running an input stream, resolved through
    /// `proc_name` / `proc_pidpath` (case preserved, deduplicated, sorted).
    ///
    /// Uses the macOS 14 process object properties. On older systems, or if CoreAudio does not expose
    /// process objects, the list is empty. This is a read-only query; it does not open any device.
    pub fn active_input_client_names() -> Vec<String> {
        let processes = get_object_ids(
            K_AUDIO_OBJECT_SYSTEM_OBJECT,
            K_AUDIO_HARDWARE_PROPERTY_PROCESS_OBJECT_LIST,
        );
        let self_pid = std::process::id() as i32;
        let mut unique = std::collections::BTreeSet::new();
        let mut seen_pids = std::collections::BTreeSet::new();
        for process in processes {
            let running =
                get_u32_property(process, K_AUDIO_PROCESS_PROPERTY_IS_RUNNING_INPUT).unwrap_or(0);
            if running != 1 {
                continue;
            }
            let Some(pid_raw) = get_u32_property(process, K_AUDIO_PROCESS_PROPERTY_PID) else {
                continue;
            };
            let pid = pid_raw as i32;
            if pid <= 0 || pid == self_pid || !seen_pids.insert(pid) {
                continue;
            }
            for name in process_display_names(pid) {
                if !name.is_empty() {
                    unique.insert(name);
                }
            }
        }
        unique.into_iter().collect()
    }

    fn is_usb_dualsense_device_id(
        device_id: u32,
        usb_ids: &std::collections::BTreeSet<u32>,
    ) -> bool {
        if usb_ids.contains(&device_id) {
            return true;
        }
        let Some(name) = copy_cfstring_property(device_id, K_AUDIO_OBJECT_PROPERTY_NAME) else {
            return false;
        };
        let Some(uid) = copy_cfstring_property(device_id, K_AUDIO_DEVICE_PROPERTY_DEVICE_UID)
        else {
            return false;
        };
        is_usb_dualsense_identity(&uid, &name)
    }

    fn process_uses_usb_dualsense(
        process: AudioObjectId,
        usb_ids: &std::collections::BTreeSet<u32>,
    ) -> bool {
        let devices = get_object_ids_scoped(
            process,
            K_AUDIO_PROCESS_PROPERTY_DEVICES,
            K_AUDIO_OBJECT_PROPERTY_SCOPE_INPUT,
        );
        for device in devices {
            // AVAudioEngine records through an aggregate of its own: inspect the active
            // sub-devices first, like upstream `MacDefaultInputPin.inputUses`.
            let parts = get_object_ids_scoped(
                device,
                K_AUDIO_AGGREGATE_DEVICE_PROPERTY_ACTIVE_SUB_DEVICE_LIST,
                K_AUDIO_OBJECT_PROPERTY_SCOPE_GLOBAL,
            );
            if parts.is_empty() {
                if input_channel_count(device) > 0 && is_usb_dualsense_device_id(device, usb_ids) {
                    return true;
                }
            } else {
                for part in parts {
                    if input_channel_count(part) > 0 && is_usb_dualsense_device_id(part, usb_ids) {
                        return true;
                    }
                }
            }
        }
        false
    }

    /// Names of processes currently recording from the physical USB DualSense microphone.
    ///
    /// Unlike [`active_input_client_names`], this only reports clients whose active input
    /// device (or one of its aggregate sub-devices) is a USB DualSense input, excluding the
    /// HAL plug-in's virtual Bluetooth microphone. It is meant for the light bar's voice
    /// reaction in pure-USB mode, where the app itself may not be the one recording.
    pub fn active_usb_dualsense_mic_clients() -> Vec<String> {
        let usb_devices: Vec<AudioInputDevice> = list_input_devices()
            .into_iter()
            .filter(|device| is_usb_dualsense_identity(&device.uid, &device.name))
            .collect();
        if usb_devices.is_empty() {
            return Vec::new();
        }
        let usb_ids: std::collections::BTreeSet<u32> =
            usb_devices.iter().map(|device| device.id).collect();
        let processes = get_object_ids(
            K_AUDIO_OBJECT_SYSTEM_OBJECT,
            K_AUDIO_HARDWARE_PROPERTY_PROCESS_OBJECT_LIST,
        );
        let self_pid = std::process::id() as i32;
        let mut unique = std::collections::BTreeSet::new();
        let mut seen_pids = std::collections::BTreeSet::new();
        for process in processes {
            let running =
                get_u32_property(process, K_AUDIO_PROCESS_PROPERTY_IS_RUNNING_INPUT).unwrap_or(0);
            if running != 1 {
                continue;
            }
            let Some(pid_raw) = get_u32_property(process, K_AUDIO_PROCESS_PROPERTY_PID) else {
                continue;
            };
            let pid = pid_raw as i32;
            if pid <= 0 || pid == self_pid || !seen_pids.insert(pid) {
                continue;
            }
            if !process_uses_usb_dualsense(process, &usb_ids) {
                continue;
            }
            for name in process_display_names(pid) {
                if !name.is_empty() {
                    unique.insert(name);
                }
            }
        }
        unique.into_iter().collect()
    }

    // MARK: - Temporary default-input pin

    /// Remembers the default input device that was active before a microphone session and switches to
    /// the DualSense microphone only for as long as the session lasts.
    ///
    /// `restore()` (and `Drop`, as a best-effort safety net) puts the original device back; the pin is
    /// never left installed permanently. If the original device disappeared before `restore()`,
    /// CoreAudio returns an error and the state is kept for a later retry/Drop.
    #[derive(Debug, Clone, Default)]
    pub struct TemporaryInputPin {
        original_id: Option<AudioDeviceId>,
        pinned_id: Option<AudioDeviceId>,
    }

    impl TemporaryInputPin {
        pub fn new() -> Self {
            Self::default()
        }

        /// The default input device recorded before pinning, if any.
        pub fn original_device_id(&self) -> Option<AudioDeviceId> {
            self.original_id
        }

        /// The recorded original device as a full [`AudioInputDevice`] (if it still exists).
        pub fn original_device(&self) -> Option<AudioInputDevice> {
            self.original_id.and_then(device_info)
        }

        /// The device currently pinned by this helper, if any.
        pub fn pinned_device_id(&self) -> Option<AudioDeviceId> {
            self.pinned_id
        }

        /// Whether this helper currently holds a temporary pin.
        pub fn is_pinned(&self) -> bool {
            self.pinned_id.is_some()
        }

        /// Record the current default input and switch the system default input to the DualSense
        /// microphone (HAL plug-in first, else a USB DualSense input).
        pub fn pin_to_dualsense(&mut self) -> Result<AudioInputDevice, String> {
            let device = find_dualsense_mic()
                .ok_or_else(|| "未找到 DualSense 麦克风输入设备".to_string())?;
            self.pin_to_device(device.id)?;
            Ok(device)
        }

        /// Pin the system default input to the virtual Bluetooth DualSense microphone, matched
        /// strictly by UID. Fails on a USB-only connection instead of selecting a physical mic.
        pub fn pin_to_bluetooth_mic(&mut self) -> Result<AudioInputDevice, String> {
            let device = find_bluetooth_mic().ok_or_else(|| {
                format!("未找到蓝牙 DualSense 虚拟麦克风（UID: {BLUETOOTH_MIC_UID}）")
            })?;
            self.pin_to_device(device.id)?;
            Ok(device)
        }

        /// Pin the system default input to the physical USB DualSense microphone, matched
        /// strictly by [`find_usb_dualsense_mic`]; never selects the virtual HAL microphone.
        pub fn pin_to_usb_mic(&mut self) -> Result<AudioInputDevice, String> {
            let device = find_usb_dualsense_mic()
                .ok_or_else(|| "未找到 USB DualSense 物理麦克风输入设备".to_string())?;
            self.pin_to_device(device.id)?;
            Ok(device)
        }

        /// Record the current default input (first pin only) and switch to `device_id`.
        ///
        /// Repeated calls while already pinned keep the original device and move the pin to the new
        /// target (e.g. after the controller was re-enumerated).
        pub fn pin_to_device(&mut self, device_id: u32) -> Result<(), String> {
            if device_id == 0 {
                return Err("无效的输入设备 ID: 0".to_string());
            }
            if self.pinned_id.is_none() {
                let original = current_default_input_id()
                    .ok_or_else(|| "无法读取当前的默认输入设备".to_string())?;
                if original != device_id {
                    set_default_input_device(device_id)?;
                }
                self.original_id = Some(original);
                self.pinned_id = Some(device_id);
            } else {
                if current_default_input_id() != Some(device_id) {
                    set_default_input_device(device_id)?;
                }
                self.pinned_id = Some(device_id);
            }
            Ok(())
        }

        /// Switch the default input back to the device recorded before [`pin_to_device`].
        ///
        /// Idempotent: returns `Ok(())` when nothing is pinned. On failure the pin state survives so the
        /// caller (or `Drop`) can retry.
        pub fn restore(&mut self) -> Result<(), String> {
            let Some(original) = self.original_id else {
                self.pinned_id = None;
                return Ok(());
            };
            // The original device may have gone offline (e.g. AirPods disconnected). Retrying
            // forever would make the engine call restore every tick and log an error each time:
            // clear the pin state and report success instead.
            if input_device_by_id(original).is_none() {
                tracing::info!(
                    "TemporaryInputPin: 原默认输入设备已离线，放弃恢复并清除 pin 状态（id={}）",
                    original
                );
                self.original_id = None;
                self.pinned_id = None;
                return Ok(());
            }
            if current_default_input_id() == Some(original) {
                self.original_id = None;
                self.pinned_id = None;
                return Ok(());
            }
            match set_default_input_device(original) {
                Ok(()) => {
                    self.original_id = None;
                    self.pinned_id = None;
                    Ok(())
                }
                Err(error) => Err(format!("恢复原来的默认输入设备 {original} 失败：{error}")),
            }
        }
    }

    impl Drop for TemporaryInputPin {
        fn drop(&mut self) {
            if self.pinned_id.is_some() {
                let _ = self.restore();
            }
        }
    }
}

#[cfg(target_os = "macos")]
#[allow(unused_imports)]
pub use imp::*;

#[cfg(not(target_os = "macos"))]
mod fallback {
    pub const BLUETOOTH_MIC_UID: &str = "com.hanyd.ds-control.audio.microphone";

    pub type AudioObjectId = u32;
    pub type AudioDeviceId = u32;
    pub type OsStatus = i32;

    #[derive(Debug, Clone, PartialEq, Eq, Hash)]
    pub struct AudioInputDevice {
        pub id: u32,
        pub uid: String,
        pub name: String,
    }

    pub fn list_input_devices() -> Vec<AudioInputDevice> {
        Vec::new()
    }

    pub fn default_input_device() -> Option<AudioInputDevice> {
        None
    }

    pub fn current_default_input_id() -> Option<AudioDeviceId> {
        None
    }

    pub fn set_default_input_device(_device_id: u32) -> Result<(), String> {
        Err("默认输入设备切换仅支持 macOS".to_string())
    }

    pub fn input_device_by_id(_device_id: u32) -> Option<AudioInputDevice> {
        None
    }

    pub fn find_dualsense_mic() -> Option<AudioInputDevice> {
        None
    }

    pub fn find_usb_dualsense_mic() -> Option<AudioInputDevice> {
        None
    }

    pub fn find_bluetooth_mic() -> Option<AudioInputDevice> {
        None
    }

    pub fn active_input_client_names() -> Vec<String> {
        Vec::new()
    }

    pub fn active_usb_dualsense_mic_clients() -> Vec<String> {
        Vec::new()
    }

    pub(crate) fn input_channel_count(_device_id: AudioDeviceId) -> u32 {
        0
    }

    #[derive(Debug, Clone, Default)]
    pub struct TemporaryInputPin {
        original_id: Option<AudioDeviceId>,
        pinned_id: Option<AudioDeviceId>,
    }

    impl TemporaryInputPin {
        pub fn new() -> Self {
            Self::default()
        }

        pub fn original_device_id(&self) -> Option<AudioDeviceId> {
            self.original_id
        }

        pub fn original_device(&self) -> Option<AudioInputDevice> {
            None
        }

        pub fn pinned_device_id(&self) -> Option<AudioDeviceId> {
            self.pinned_id
        }

        pub fn is_pinned(&self) -> bool {
            self.pinned_id.is_some()
        }

        pub fn pin_to_dualsense(&mut self) -> Result<AudioInputDevice, String> {
            Err("DualSense 麦克风仅支持 macOS".to_string())
        }

        pub fn pin_to_bluetooth_mic(&mut self) -> Result<AudioInputDevice, String> {
            Err("蓝牙 DualSense 虚拟麦克风仅支持 macOS".to_string())
        }

        pub fn pin_to_usb_mic(&mut self) -> Result<AudioInputDevice, String> {
            Err("USB DualSense 麦克风仅支持 macOS".to_string())
        }

        pub fn pin_to_device(&mut self, _device_id: u32) -> Result<(), String> {
            Err("默认输入设备固定仅支持 macOS".to_string())
        }

        pub fn restore(&mut self) -> Result<(), String> {
            self.original_id = None;
            self.pinned_id = None;
            Ok(())
        }
    }

    impl Drop for TemporaryInputPin {
        fn drop(&mut self) {
            let _ = self.restore();
        }
    }
}

#[cfg(not(target_os = "macos"))]
#[allow(unused_imports)]
pub use fallback::*;
