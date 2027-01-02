//! macOS DualSense HID transport.
//!
//! One high-priority thread owns the `IOHIDManager` and runs its own
//! `CFRunLoop`; device arrival, removal, every input report and every feature
//! read happen there. This mirrors the hardware-tested Swift implementation
//! (`MacHID.swift` / `HIDConnection.swift`):
//!
//! * Matching: Sony DualSense and DualSense Edge (VID `0x054C`, PID `0x0CE6` /
//!   `0x0DF2`, Generic Desktop / GamePad usage `0x01` / `0x05`).
//! * Bluetooth microphone frames bypass the event channel entirely: when
//!   [`ds_core::protocol::is_bt_mic_packet`] matches, the registered `mic_cb`
//!   is invoked right here on the HID thread.
//! * One controller on both links is one controller. While the cable is in,
//!   input and ordinary output use USB; the Bluetooth link is seized, hidden
//!   from the engine and kept only as a writer for Bluetooth audio / coils and
//!   as a microphone source.
//! * Seize: in desktop-control mode the active device is opened with
//!   `kIOHIDOptionsTypeSeizeDevice`, so macOS never acts on PS / Create. When
//!   game passthrough is on, the active device is released to shared access
//!   (a held Bluetooth twin stays seized so the game does not see the same
//!   controller twice). Once a minute, while only sticks or triggers move and
//!   no button is down, the active device is lent back to macOS for 50 ms to
//!   reset its Bluetooth idle disconnect timer, then seized again. If a button
//!   is pressed during those 50 ms the controller stays lent until it is
//!   released, so macOS never sees half a press.
//! * Feature report `0x05` is read on connect (it also switches a Bluetooth
//!   controller from `0x01` short reports to `0x31` full reports). If a `0x01`
//!   short report appears again, the calibration is re-read; a fresh
//!   [`HidEvent::Connected`] carries the updated calibration.
//!
//! Event contract: [`HidEvent::Connected`] is emitted when the active
//! controller appears and whenever its transport, dual-link state or IMU
//! calibration changes; treat it as an idempotent state update. Switching
//! transport (for example Bluetooth to USB when the cable is plugged in) emits
//! [`HidEvent::Disconnected`] followed by [`HidEvent::Connected`]. Only one
//! controller is exposed at a time; additional controllers stay shared and
//! unreported until the active one disconnects.

use crossbeam_channel::Sender;
use ds_core::protocol::{ImuCalibration, Transport};
use std::sync::Arc;

/// Events sent from the HID thread to the engine over the channel supplied to
/// [`HidManager::start`].
#[derive(Debug, Clone)]
pub enum HidEvent {
    /// The active controller is ready, or its transport / dual-link state /
    /// calibration changed. `dual_link_bt` is true when the controller is in
    /// use over USB while its Bluetooth link is held back for audio.
    Connected {
        transport: Transport,
        dual_link_bt: bool,
        calibration: ImuCalibration,
    },
    /// The active controller is gone (or its link switched, followed
    /// immediately by a new `Connected`).
    Disconnected,
    /// One raw input report; microphone frames never appear here.
    InputReport {
        transport: Transport,
        report_id: u32,
        bytes: Vec<u8>,
    },
}

/// The macOS DualSense HID manager.
///
/// Cheap to share behind an `Arc`; `write_output` / `write_bt_raw` are
/// synchronous and safe to call from the engine thread, `stop` is idempotent
/// and is also called from `Drop`.
pub struct HidManager {
    #[cfg(target_os = "macos")]
    inner: macos::ManagerInner,
}

impl HidManager {
    /// Start watching for DualSense controllers.
    ///
    /// `event_tx` receives [`HidEvent`]s in order from the HID thread;
    /// `mic_cb` receives Bluetooth microphone packets directly on the HID
    /// thread (never via the channel or a main-thread hop).
    ///
    /// Returns an error when the HID thread or `IOHIDManager` cannot be
    /// started (most often a missing Input Monitoring grant).
    pub fn start(
        event_tx: Sender<HidEvent>,
        mic_cb: Arc<dyn Fn(&[u8]) + Send + Sync>,
    ) -> Result<Self, String> {
        #[cfg(target_os = "macos")]
        {
            Ok(Self {
                inner: macos::ManagerInner::start(event_tx, mic_cb)?,
            })
        }
        #[cfg(not(target_os = "macos"))]
        {
            let _ = (event_tx, mic_cb);
            Err("HID 仅在 macOS 上可用".to_string())
        }
    }

    /// Send one 63-byte USB output report (id `0x02` first) over the active
    /// transport.
    ///
    /// USB gets the bytes verbatim; Bluetooth wraps them into a sealed 78-byte
    /// `0x31` packet with the next shared sequence nibble and CRC-32. With a
    /// dual link the active transport is USB, so this goes over the cable.
    pub fn write_output(&self, usb_report_63: &[u8; 63]) -> Result<(), String> {
        #[cfg(target_os = "macos")]
        {
            self.inner.write_output(usb_report_63)
        }
        #[cfg(not(target_os = "macos"))]
        {
            let _ = usb_report_63;
            Err("HID 仅在 macOS 上可用".to_string())
        }
    }

    /// Send a Bluetooth audio / voice-coil / microphone-control packet.
    ///
    /// `report_id` is `0x31` (audio / coils) or `0x32` (microphone control);
    /// `packet` is the full unsealed report (report id first, CRC last). The
    /// sequence nibble is filled in and the packet is sealed with CRC-32 before
    /// writing. Writes go over the active Bluetooth link, or over the held
    /// Bluetooth twin's handle while the controller is docked over USB. Fails
    /// when no Bluetooth writer is available.
    pub fn write_bt_raw(&self, report_id: u8, packet: &[u8]) -> Result<(), String> {
        #[cfg(target_os = "macos")]
        {
            self.inner.write_bt_raw(report_id, packet)
        }
        #[cfg(not(target_os = "macos"))]
        {
            let _ = (report_id, packet);
            Err("HID 仅在 macOS 上可用".to_string())
        }
    }

    /// Send a Bluetooth HID feature report (such as `0x08` Bluetooth control power-off)
    /// to the active Bluetooth controller. Fails when the active transport is not Bluetooth.
    pub fn write_bt_feature(&self, report_id: u8, packet: &[u8]) -> Result<(), String> {
        #[cfg(target_os = "macos")]
        {
            self.inner.write_bt_feature(report_id, packet)
        }
        #[cfg(not(target_os = "macos"))]
        {
            let _ = (report_id, packet);
            Err("HID 仅在 macOS 上可用".to_string())
        }
    }

    /// Reports received so far over the controller's Bluetooth link, microphone
    /// frames included. Their rate shows the link interval actually in effect.
    pub fn bt_report_count(&self) -> u64 {
        #[cfg(target_os = "macos")]
        {
            self.inner.bt_report_count()
        }
        #[cfg(not(target_os = "macos"))]
        {
            0
        }
    }

    /// Release (true) or retake (false) the active controller's seize for game
    /// passthrough. Blocks briefly until the HID thread has applied the change.
    pub fn set_passthrough(&self, passthrough: bool) {
        #[cfg(target_os = "macos")]
        {
            self.inner.set_passthrough(passthrough);
        }
        #[cfg(not(target_os = "macos"))]
        {
            let _ = passthrough;
        }
    }

    /// Stop the HID thread, close the manager and release all devices. Safe to
    /// call more than once and from any thread.
    pub fn stop(&self) {
        #[cfg(target_os = "macos")]
        {
            self.inner.stop();
        }
    }
}

impl Drop for HidManager {
    fn drop(&mut self) {
        self.stop();
    }
}

#[cfg(target_os = "macos")]
mod macos {
    use super::HidEvent;
    use core_foundation::array::CFArray;
    use core_foundation::base::{
        CFGetTypeID, CFIndex, CFRelease, CFRetain, CFType, CFTypeRef, TCFType,
    };
    use core_foundation::dictionary::CFDictionary;
    use core_foundation::number::{CFNumber, CFNumberRef};
    use core_foundation::runloop::{
        kCFRunLoopCommonModes, kCFRunLoopDefaultMode, CFRunLoopGetCurrent, CFRunLoopRef,
        CFRunLoopRunInMode, CFRunLoopStop,
    };
    use core_foundation::string::{CFString, CFStringRef};
    use crossbeam_channel::Sender;
    use ds_core::idle::is_moving;
    use ds_core::protocol::{
        is_bt_mic_packet, is_bt_short_report, parse_bt_input, parse_calibration, parse_usb_input,
        seal_bt_packet, wrap_bt_output, ImuCalibration, Transport,
    };
    use parking_lot::Mutex;
    use std::collections::{HashMap, VecDeque};
    use std::ffi::c_void;
    use std::os::raw::c_int;
    use std::ptr;
    use std::sync::atomic::{AtomicBool, AtomicU64, AtomicU8, Ordering};
    use std::sync::mpsc::{self, SyncSender};
    use std::sync::{Arc, OnceLock, Weak};
    use std::thread::{self, JoinHandle, ThreadId};
    use std::time::{Duration, Instant};

    const VENDOR_ID: i32 = 0x054C;
    const PRODUCT_IDS: [i32; 2] = [0x0CE6, 0x0DF2]; // DualSense, DualSense Edge
    const USAGE_PAGE: i32 = 0x01; // Generic Desktop
    const USAGE: i32 = 0x05; // Game Pad

    const K_IOHID_REPORT_TYPE_INPUT: u32 = 0;
    const K_IOHID_REPORT_TYPE_OUTPUT: u32 = 1;
    const K_IOHID_REPORT_TYPE_FEATURE: u32 = 2;
    const K_IOHID_OPTIONS_TYPE_NONE: u32 = 0;
    const K_IOHID_OPTIONS_TYPE_SEIZE_DEVICE: u32 = 1;
    const K_IORETURN_SUCCESS: i32 = 0;
    const K_IORETURN_EXCLUSIVE_ACCESS: i32 = 0xE00002C5_u32 as i32;
    const K_IORETURN_NOT_PERMITTED: i32 = 0xE00002E2_u32 as i32;

    /// Bluetooth 0x31 input reports are 78 bytes; a Bluetooth descriptor may
    /// advertise less than the controller sends, so never allocate less.
    const INPUT_BUFFER_MIN: usize = 78;
    const INPUT_BUFFER_MAX: usize = 4096;
    const DEFAULT_INPUT_BUFFER: usize = 64;

    const FEATURE_CALIBRATION_ID: u8 = 0x05;
    const FEATURE_CALIBRATION_LENGTH: usize = 41;
    const FEATURE_PAIRING_ID: u8 = 0x09;
    const PAIRING_BUFFER_LENGTH: usize = 20;

    const USB_OUTPUT_REPORT_ID: u8 = 0x02;
    const BT_OUTPUT_REPORT_ID: u8 = 0x31;
    const BT_MIC_CONTROL_ID: u8 = 0x32;
    const OUTPUT_SEQUENCE_MASK: u8 = 0x0F;

    const LEND_EVERY: Duration = Duration::from_secs(60);
    const LEND_FOR: Duration = Duration::from_millis(50);
    const MIC_QUIET: Duration = Duration::from_secs(1);
    const SHORT_REPORT_CALIBRATION_RETRY: Duration = Duration::from_secs(1);
    const RUN_LOOP_SLICE: Duration = Duration::from_millis(10);
    const STARTUP_TIMEOUT: Duration = Duration::from_secs(3);
    const PASSTHROUGH_TIMEOUT: Duration = Duration::from_millis(500);

    const QOS_CLASS_USER_INTERACTIVE: u32 = 0x21;

    type IOReturn = i32;
    type IOOptionBits = u32;
    type IOHIDManagerRef = *mut c_void;
    type IOHIDDeviceRef = *mut c_void;
    type IOHIDReportType = u32;

    type IOHIDDeviceCallback = extern "C" fn(*mut c_void, IOReturn, *mut c_void, IOHIDDeviceRef);
    type IOHIDReportCallback =
        extern "C" fn(*mut c_void, IOReturn, *mut c_void, IOHIDReportType, u32, *mut u8, CFIndex);

    #[link(name = "IOKit", kind = "framework")]
    extern "C" {
        fn IOHIDManagerCreate(allocator: *const c_void, options: IOOptionBits) -> IOHIDManagerRef;
        fn IOHIDManagerSetDeviceMatchingMultiple(manager: IOHIDManagerRef, multiple: *const c_void);
        fn IOHIDManagerRegisterDeviceMatchingCallback(
            manager: IOHIDManagerRef,
            callback: Option<IOHIDDeviceCallback>,
            context: *mut c_void,
        );
        fn IOHIDManagerRegisterDeviceRemovalCallback(
            manager: IOHIDManagerRef,
            callback: Option<IOHIDDeviceCallback>,
            context: *mut c_void,
        );
        fn IOHIDManagerScheduleWithRunLoop(
            manager: IOHIDManagerRef,
            run_loop: CFRunLoopRef,
            mode: CFStringRef,
        );
        fn IOHIDManagerUnscheduleFromRunLoop(
            manager: IOHIDManagerRef,
            run_loop: CFRunLoopRef,
            mode: CFStringRef,
        );
        fn IOHIDManagerOpen(manager: IOHIDManagerRef, options: IOOptionBits) -> IOReturn;
        fn IOHIDManagerClose(manager: IOHIDManagerRef, options: IOOptionBits) -> IOReturn;

        fn IOHIDDeviceOpen(device: IOHIDDeviceRef, options: IOOptionBits) -> IOReturn;
        fn IOHIDDeviceClose(device: IOHIDDeviceRef, options: IOOptionBits) -> IOReturn;
        fn IOHIDDeviceGetProperty(device: IOHIDDeviceRef, key: CFStringRef) -> CFTypeRef;
        fn IOHIDDeviceRegisterInputReportCallback(
            device: IOHIDDeviceRef,
            report: *mut u8,
            report_length: CFIndex,
            callback: Option<IOHIDReportCallback>,
            context: *mut c_void,
        );
        fn IOHIDDeviceGetReport(
            device: IOHIDDeviceRef,
            report_type: IOHIDReportType,
            report_id: CFIndex,
            report: *mut u8,
            report_length: *mut CFIndex,
        ) -> IOReturn;
        fn IOHIDDeviceSetReport(
            device: IOHIDDeviceRef,
            report_type: IOHIDReportType,
            report_id: CFIndex,
            report: *const u8,
            report_length: CFIndex,
        ) -> IOReturn;
    }

    extern "C" {
        /// Raises only this thread's QoS class (pthread/qos.h).
        fn pthread_set_qos_class_self_np(qos_class: u32, priority: c_int) -> c_int;
    }

    /// A retained `IOHIDDeviceRef`, safe to keep in shared route snapshots and
    /// to use as a writer from the engine thread.
    ///
    /// Each clone owns one Core Foundation reference and `Drop` releases
    /// exactly one. Do not derive `Clone`: copying the raw pointer would cause
    /// a double `CFRelease` as soon as a route snapshot is dropped.
    struct DeviceHandle(IOHIDDeviceRef);

    impl Clone for DeviceHandle {
        fn clone(&self) -> Self {
            unsafe { Self::retain(self.0) }
        }
    }

    // IOHIDDeviceRef is a Core Foundation object; CFRetain/CFRelease and
    // IOHIDDeviceSetReport are thread-safe.
    unsafe impl Send for DeviceHandle {}
    unsafe impl Sync for DeviceHandle {}

    impl DeviceHandle {
        unsafe fn retain(device: IOHIDDeviceRef) -> Self {
            if !device.is_null() {
                CFRetain(device as CFTypeRef);
            }
            Self(device)
        }

        fn raw(&self) -> IOHIDDeviceRef {
            self.0
        }
    }

    impl Drop for DeviceHandle {
        fn drop(&mut self) {
            if !self.0.is_null() {
                unsafe { CFRelease(self.0 as CFTypeRef) };
            }
        }
    }

    /// Everything known about one matched HID interface (a controller can have
    /// one USB entry and one Bluetooth entry).
    struct DeviceEntry {
        key: u64,
        device: DeviceHandle,
        transport: Transport,
        /// Controller address (`mac:<12 hex>`), or a per-device fallback key.
        identity: String,
        seized: bool,
        /// False once releasing seize left the handle closed (shared reopen
        /// failed). A closed handle is excluded from routing and selection.
        handle_open: bool,
        calibration: ImuCalibration,
    }

    /// The controller currently exposed to the engine.
    #[derive(Clone)]
    struct ActiveController {
        identity: String,
        transport: Transport,
        active_key: u64,
        /// Bluetooth device held back while the cable is the active link.
        companion_bt_key: Option<u64>,
        dual_link_bt: bool,
        calibration: ImuCalibration,
    }

    fn connected_event(active: &ActiveController) -> HidEvent {
        HidEvent::Connected {
            transport: active.transport,
            dual_link_bt: active.dual_link_bt,
            calibration: active.calibration.clone(),
        }
    }

    /// Whether the engine-visible active link changed (as opposed to only the
    /// dual-link / calibration state of the same link).
    fn active_link_changed(old: Option<&ActiveController>, new: Option<&ActiveController>) -> bool {
        match (old, new) {
            (None, None) => false,
            (None, Some(_)) | (Some(_), None) => true,
            (Some(old), Some(new)) => {
                old.active_key != new.active_key
                    || old.identity != new.identity
                    || old.transport != new.transport
            }
        }
    }

    /// Events that take the engine from `old` to `new`.
    fn transition_events(
        old: Option<&ActiveController>,
        new: Option<&ActiveController>,
    ) -> Vec<HidEvent> {
        match (old, new) {
            (None, None) => Vec::new(),
            (None, Some(new)) => vec![connected_event(new)],
            (Some(_), None) => vec![HidEvent::Disconnected],
            (Some(old), Some(new)) => {
                if old.identity == new.identity
                    && old.transport == new.transport
                    && old.active_key == new.active_key
                    && old.dual_link_bt == new.dual_link_bt
                    && old.calibration == new.calibration
                {
                    Vec::new()
                } else if old.identity != new.identity
                    || old.transport != new.transport
                    || old.active_key != new.active_key
                {
                    vec![HidEvent::Disconnected, connected_event(new)]
                } else {
                    vec![connected_event(new)]
                }
            }
        }
    }

    /// What the engine-thread writers need, kept in its own mutex so writes do
    /// not touch the device session state.
    #[derive(Clone, Default)]
    struct RouteSnapshot {
        active_device: Option<DeviceHandle>,
        active_transport: Option<Transport>,
        /// Bluetooth link used by `write_bt_raw`: the active link over
        /// Bluetooth, or the held twin over USB.
        bt_writer: Option<DeviceHandle>,
    }

    struct HidThreadState {
        devices: HashMap<u64, DeviceEntry>,
        active: Option<ActiveController>,
        lending: bool,
        lent_since: Option<Instant>,
        last_lend: Instant,
        held: bool,
        moving: bool,
        last_mic: Option<Instant>,
        last_short_calibration: Option<Instant>,
    }

    impl HidThreadState {
        fn new(now: Instant) -> Self {
            Self {
                devices: HashMap::new(),
                active: None,
                lending: false,
                lent_since: None,
                last_lend: now,
                held: false,
                moving: false,
                last_mic: None,
                last_short_calibration: None,
            }
        }

        /// Whether `key` is the active controller's Bluetooth link, in use or held back.
        fn is_bt_link(&self, key: u64) -> bool {
            self.active.as_ref().is_some_and(|active| {
                (active.transport == Transport::Bluetooth && active.active_key == key)
                    || active.companion_bt_key == Some(key)
            })
        }

        /// Choose the link to use for one controller: USB wins over Bluetooth;
        /// when USB is active, a present Bluetooth link becomes the held twin.
        fn pick_active(&self, identity: &str) -> Option<ActiveController> {
            let mut usb: Option<&DeviceEntry> = None;
            let mut bluetooth: Option<&DeviceEntry> = None;
            for entry in self
                .devices
                .values()
                .filter(|d| d.identity == identity && d.handle_open)
            {
                match entry.transport {
                    Transport::Usb => {
                        if usb.map_or(true, |current| entry.key < current.key) {
                            usb = Some(entry);
                        }
                    }
                    Transport::Bluetooth => {
                        if bluetooth.map_or(true, |current| entry.key < current.key) {
                            bluetooth = Some(entry);
                        }
                    }
                }
            }
            if let Some(usb) = usb {
                let companion_bt_key = bluetooth.map(|entry| entry.key);
                Some(ActiveController {
                    identity: identity.to_string(),
                    transport: Transport::Usb,
                    active_key: usb.key,
                    companion_bt_key,
                    dual_link_bt: companion_bt_key.is_some(),
                    calibration: usb.calibration.clone(),
                })
            } else {
                bluetooth.map(|entry| ActiveController {
                    identity: identity.to_string(),
                    transport: Transport::Bluetooth,
                    active_key: entry.key,
                    companion_bt_key: None,
                    dual_link_bt: false,
                    calibration: entry.calibration.clone(),
                })
            }
        }

        /// Deterministic pick among controllers when several are present:
        /// prefer one that has a USB link, then the lowest identity string.
        fn any_identity(&self) -> Option<String> {
            let mut chosen: Option<(&str, bool)> = None;
            for entry in self.devices.values().filter(|entry| entry.handle_open) {
                let identity = entry.identity.as_str();
                // Does this controller have a USB link?
                let has_usb = self.devices.values().any(|other| {
                    other.handle_open
                        && other.identity == identity
                        && other.transport == Transport::Usb
                });
                let candidate = (identity, has_usb);
                chosen = match chosen {
                    None => Some(candidate),
                    Some((current, current_usb)) => {
                        if (has_usb && !current_usb)
                            || (has_usb == current_usb && identity < current)
                        {
                            Some(candidate)
                        } else {
                            Some((current, current_usb))
                        }
                    }
                };
            }
            chosen.map(|(identity, _)| identity.to_string())
        }

        fn set_active(&mut self, active: ActiveController, now: Instant) {
            self.active = Some(active);
            self.lending = false;
            self.lent_since = None;
            self.last_lend = now;
            self.held = false;
            self.moving = false;
            self.last_short_calibration = None;
        }

        fn activate_identity(
            &mut self,
            shared: &Shared,
            identity: &str,
            now: Instant,
        ) -> Vec<HidEvent> {
            let old_active = self.active.clone();
            let Some(active) = self.pick_active(identity) else {
                return Vec::new();
            };
            self.set_active(active, now);
            // Seize and publish the route first: sync_route can close the new
            // handle and degrade back to a live link or clear state.active, so
            // only announce what actually survived.
            let _ = shared.sync_route(self, now);
            if active_link_changed(old_active.as_ref(), self.active.as_ref()) {
                shared.reset_output_sequence();
            }
            transition_events(old_active.as_ref(), self.active.as_ref())
        }

        /// Apply a new link choice for the currently active controller.
        fn apply_new_active(
            &mut self,
            shared: &Shared,
            new_active: ActiveController,
            now: Instant,
        ) -> Vec<HidEvent> {
            let old_active = self.active.clone();
            let same_link = old_active.as_ref().map_or(false, |old| {
                old.active_key == new_active.active_key
                    && old.identity == new_active.identity
                    && old.transport == new_active.transport
            });
            if same_link {
                // Same live link: only dual-link state/calibration changed;
                // preserve the lend/held timers.
                self.active = Some(new_active);
            } else {
                self.set_active(new_active, now);
            }
            // Apply seize/route first. sync_route can close the candidate
            // handle and drop back to a live link (or clear state.active);
            // report only the transition that actually survived.
            let _ = shared.sync_route(self, now);
            if active_link_changed(old_active.as_ref(), self.active.as_ref()) {
                shared.reset_output_sequence();
            }
            transition_events(old_active.as_ref(), self.active.as_ref())
        }
    }

    enum Command {
        SetPassthrough {
            passthrough: bool,
            reply: Option<SyncSender<()>>,
        },
    }

    struct Shared {
        event_tx: Sender<HidEvent>,
        mic_cb: Arc<dyn Fn(&[u8]) + Send + Sync>,
        passthrough: AtomicBool,
        running: AtomicBool,
        output_seq: AtomicU8,
        /// See `HidManager::bt_report_count`.
        bt_reports: AtomicU64,
        state: Mutex<HidThreadState>,
        /// Serialises device open/close/seize changes with writes; always
        /// locked before `route` (and after `state` when both are held).
        device_lock: Mutex<()>,
        route: Mutex<RouteSnapshot>,
        commands: Mutex<VecDeque<Command>>,
        /// Address of this thread's `CFRunLoop` (as `usize` so `Shared` stays
        /// `Send + Sync`), for `CFRunLoopStop` from `stop()`.
        run_loop: Mutex<Option<usize>>,
        hid_thread_id: Mutex<Option<ThreadId>>,
        self_weak: OnceLock<Weak<Shared>>,
    }

    /// Per-device input callback context. Intentionally leaked for the process
    /// lifetime, as in the Swift implementation: IOKit can still deliver a
    /// report after a device was removed, and a freed context would be a
    /// use-after-free. It holds only a `Weak<Shared>`, so a stopped manager's
    /// state can still be dropped.
    struct SubscriptionCtx {
        shared: Weak<Shared>,
        key: u64,
        transport: Transport,
        device: DeviceHandle,
        /// Input report buffer; its pointer is registered with IOKit and must
        /// stay put (`buffer` inside a leaked `Box<SubscriptionCtx>`).
        buffer: Box<[u8]>,
    }

    fn transport_tag(transport: Transport) -> &'static str {
        match transport {
            Transport::Usb => "usb",
            Transport::Bluetooth => "bt",
        }
    }

    fn normalize_bt_serial(serial: &str) -> Option<String> {
        let digits: String = serial
            .chars()
            .filter(|c| c.is_ascii_hexdigit())
            .map(|c| c.to_ascii_lowercase())
            .collect();
        (digits.len() == 12).then_some(digits)
    }

    fn device_string_property(device: IOHIDDeviceRef, key: &str) -> Option<String> {
        let key = CFString::new(key);
        let value = unsafe { IOHIDDeviceGetProperty(device, key.as_concrete_TypeRef()) };
        if value.is_null() {
            return None;
        }
        unsafe {
            if CFGetTypeID(value) != CFString::type_id() {
                return None;
            }
            let string: CFString = TCFType::wrap_under_get_rule(value as CFStringRef);
            Some(string.to_string())
        }
    }

    fn device_i32_property(device: IOHIDDeviceRef, key: &str) -> Option<i32> {
        let key = CFString::new(key);
        let value = unsafe { IOHIDDeviceGetProperty(device, key.as_concrete_TypeRef()) };
        if value.is_null() {
            return None;
        }
        unsafe {
            if CFGetTypeID(value) != CFNumber::type_id() {
                return None;
            }
            let number: CFNumber = TCFType::wrap_under_get_rule(value as CFNumberRef);
            number.to_i32()
        }
    }

    fn get_report_raw(
        device: IOHIDDeviceRef,
        report_type: IOHIDReportType,
        report_id: u8,
        buffer: &mut [u8],
    ) -> Option<usize> {
        let mut length = buffer.len() as CFIndex;
        let result = unsafe {
            IOHIDDeviceGetReport(
                device,
                report_type,
                report_id as CFIndex,
                buffer.as_mut_ptr(),
                &mut length,
            )
        };
        if result == K_IORETURN_SUCCESS && length > 0 && (length as usize) <= buffer.len() {
            Some(length as usize)
        } else {
            None
        }
    }

    /// Read feature report 0x05 (41 bytes, report id first) and parse it.
    /// Also wakes a Bluetooth controller into sending full 0x31 reports.
    fn read_calibration(device: IOHIDDeviceRef) -> Option<ImuCalibration> {
        let mut buffer = [0u8; FEATURE_CALIBRATION_LENGTH];
        buffer[0] = FEATURE_CALIBRATION_ID;
        let length = get_report_raw(
            device,
            K_IOHID_REPORT_TYPE_FEATURE,
            FEATURE_CALIBRATION_ID,
            &mut buffer,
        )?;
        let bytes: Vec<u8> = if length >= FEATURE_CALIBRATION_LENGTH {
            buffer[..FEATURE_CALIBRATION_LENGTH].to_vec()
        } else if length == FEATURE_CALIBRATION_LENGTH - 1 {
            // Some transports strip the report id; put it back for the parser.
            let mut with_id = Vec::with_capacity(FEATURE_CALIBRATION_LENGTH);
            with_id.push(FEATURE_CALIBRATION_ID);
            with_id.extend_from_slice(&buffer[..length]);
            with_id
        } else {
            return None;
        };
        Some(parse_calibration(&bytes))
    }

    /// Read the controller's Bluetooth address from feature report 0x09: the
    /// report id followed by six address bytes, lowest byte first.
    fn read_pairing_address(device: IOHIDDeviceRef) -> Option<String> {
        let mut buffer = [0u8; PAIRING_BUFFER_LENGTH];
        let length = get_report_raw(
            device,
            K_IOHID_REPORT_TYPE_FEATURE,
            FEATURE_PAIRING_ID,
            &mut buffer,
        )?;
        if length < 7 {
            return None;
        }
        let start = if buffer[0] == FEATURE_PAIRING_ID {
            1
        } else {
            0
        };
        if length < start + 6 {
            return None;
        }
        const HEX: &[u8; 16] = b"0123456789abcdef";
        let mut mac = String::with_capacity(12);
        for byte in buffer[start..start + 6].iter().rev() {
            mac.push(HEX[(byte >> 4) as usize] as char);
            mac.push(HEX[(byte & 0x0F) as usize] as char);
        }
        if mac == "000000000000" {
            None
        } else {
            Some(mac)
        }
    }

    fn manager_open_error(result: IOReturn) -> String {
        let hint = if result == K_IORETURN_EXCLUSIVE_ACCESS {
            "；手柄可能正被其他程序独占（例如旧的 DS Control 仍在运行）"
        } else if result == K_IORETURN_NOT_PERMITTED {
            "；可能缺少“输入监控”权限"
        } else {
            ""
        };
        format!(
            "无法打开 IOHIDManager: IOReturn=0x{:08X}{hint}",
            result as u32
        )
    }

    fn configure_matching(manager: IOHIDManagerRef) -> Result<(), String> {
        let vendor_key = CFString::new("VendorID");
        let product_key = CFString::new("ProductID");
        let usage_page_key = CFString::new("DeviceUsagePage");
        let usage_key = CFString::new("DeviceUsage");
        let vendor = CFNumber::from(VENDOR_ID);
        let usage_page = CFNumber::from(USAGE_PAGE);
        let usage = CFNumber::from(USAGE);
        let mut dictionaries: Vec<CFDictionary<CFString, CFType>> =
            Vec::with_capacity(PRODUCT_IDS.len());
        for product_id in PRODUCT_IDS {
            let product = CFNumber::from(product_id);
            dictionaries.push(CFDictionary::from_CFType_pairs(&[
                (vendor_key.clone(), vendor.as_CFType()),
                (product_key.clone(), product.as_CFType()),
                (usage_page_key.clone(), usage_page.as_CFType()),
                (usage_key.clone(), usage.as_CFType()),
            ]));
        }
        let matching = CFArray::from_CFTypes(&dictionaries);
        unsafe {
            IOHIDManagerSetDeviceMatchingMultiple(
                manager,
                matching.as_concrete_TypeRef() as *const c_void,
            );
        }
        Ok(())
    }

    #[derive(Debug, Clone, Copy, PartialEq, Eq)]
    enum SeizeError {
        /// Seize was requested but the handle had to be reopened shared.
        SharedFallback,
        /// The handle is closed: reopening it shared failed.
        Closed,
    }

    impl std::fmt::Display for SeizeError {
        fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
            match self {
                Self::SharedFallback => {
                    write!(formatter, "无法独占手柄（SeizeDevice），已退回共享打开")
                }
                Self::Closed => write!(formatter, "释放独占后无法以共享方式重开手柄，句柄已关闭"),
            }
        }
    }

    /// Switch one device between shared access and a seized open. Mirrors the
    /// probe from design 4.2: an already-open handle ignores the seize option,
    /// so the handle is closed and reopened; the input callback survives.
    ///
    /// Returns `Err(SharedFallback)` when seizing failed but the shared reopen
    /// worked (the device is still usable), and `Err(Closed)` when the handle
    /// was closed and could not be reopened (it must not be used again).
    fn set_device_seized(device: IOHIDDeviceRef, seize: bool) -> Result<(), SeizeError> {
        unsafe {
            if seize {
                let _ = IOHIDDeviceClose(device, K_IOHID_OPTIONS_TYPE_NONE);
                let result = IOHIDDeviceOpen(device, K_IOHID_OPTIONS_TYPE_SEIZE_DEVICE);
                if result != K_IORETURN_SUCCESS {
                    let reopen = IOHIDDeviceOpen(device, K_IOHID_OPTIONS_TYPE_NONE);
                    if reopen == K_IORETURN_SUCCESS {
                        tracing::warn!(
                            "无法独占手柄（SeizeDevice）: IOReturn=0x{:08X}，已退回共享打开",
                            result as u32
                        );
                        Err(SeizeError::SharedFallback)
                    } else {
                        tracing::error!(
                            "无法独占手柄（SeizeDevice）: IOReturn=0x{:08X}；退回共享打开也失败（IOReturn=0x{:08X}），句柄已关闭",
                            result as u32,
                            reopen as u32
                        );
                        Err(SeizeError::Closed)
                    }
                } else {
                    Ok(())
                }
            } else {
                let _ = IOHIDDeviceClose(device, K_IOHID_OPTIONS_TYPE_SEIZE_DEVICE);
                let result = IOHIDDeviceOpen(device, K_IOHID_OPTIONS_TYPE_NONE);
                if result != K_IORETURN_SUCCESS {
                    tracing::error!(
                        "释放独占（重新共享打开）失败: IOReturn=0x{:08X}；该手柄句柄已关闭",
                        result as u32
                    );
                    Err(SeizeError::Closed)
                } else {
                    Ok(())
                }
            }
        }
    }

    fn build_route(state: &HidThreadState) -> RouteSnapshot {
        let Some(active) = state.active.as_ref() else {
            return RouteSnapshot::default();
        };
        let Some(active_device) = state
            .devices
            .get(&active.active_key)
            .filter(|entry| entry.handle_open)
            .map(|entry| entry.device.clone())
        else {
            return RouteSnapshot::default();
        };
        let bt_writer = if active.transport == Transport::Bluetooth {
            Some(active_device.clone())
        } else {
            active.companion_bt_key.and_then(|key| {
                state
                    .devices
                    .get(&key)
                    .filter(|entry| entry.handle_open)
                    .map(|entry| entry.device.clone())
            })
        };
        RouteSnapshot {
            active_device: Some(active_device),
            active_transport: Some(active.transport),
            bt_writer,
        }
    }

    impl Shared {
        fn reset_output_sequence(&self) {
            self.output_seq.store(0, Ordering::Relaxed);
        }

        fn next_output_sequence(&self) -> u8 {
            self.output_seq.fetch_add(1, Ordering::Relaxed) & OUTPUT_SEQUENCE_MASK
        }

        fn is_hid_thread(&self) -> bool {
            let current = thread::current().id();
            self.hid_thread_id
                .lock()
                .as_ref()
                .map_or(false, |id| *id == current)
        }

        /// Recompute every device's seize state and publish the writer route.
        ///
        /// The active device is seized unless passthrough is on or it is being
        /// lent to the system for 50 ms; a held Bluetooth twin is always seized
        /// so macOS and games never see the controller twice.
        /// Recompute every device's seize state and publish the writer route.
        ///
        /// If a seize transition closes a handle (`SeizeError::Closed`) that
        /// was the active link or the held Bluetooth twin, the active selection
        /// is degraded to another live link or controller, or cleared, and the
        /// corresponding events are returned for the caller to forward.
        ///
        /// Lock order: the caller already holds `state`; this takes
        /// `device_lock` and then `route` (the global order is
        /// `state -> device_lock -> route`).
        fn sync_route(&self, state: &mut HidThreadState, now: Instant) -> Vec<HidEvent> {
            let _device_guard = self.device_lock.lock();
            let mut events = Vec::new();
            // A closed handle can promote a different link, whose seize state
            // may in turn need applying; a few bounded rounds are enough for
            // the USB/Bluetooth pairs we support.
            for _ in 0..4 {
                let passthrough = self.passthrough.load(Ordering::Acquire);
                let lending = state.lending;
                let active_key = state.active.as_ref().map(|active| active.active_key);
                let companion_key = state
                    .active
                    .as_ref()
                    .and_then(|active| active.companion_bt_key);
                let mut closed_active = false;
                let mut closed_companion = false;
                for entry in state.devices.values_mut() {
                    if !entry.handle_open {
                        continue;
                    }
                    let desired_seized = if Some(entry.key) == active_key {
                        !passthrough && !lending
                    } else {
                        Some(entry.key) == companion_key
                    };
                    if entry.seized == desired_seized {
                        continue;
                    }
                    match set_device_seized(entry.device.raw(), desired_seized) {
                        Ok(()) => entry.seized = desired_seized,
                        Err(error) => {
                            entry.seized = false;
                            if matches!(error, SeizeError::Closed) {
                                entry.handle_open = false;
                                if Some(entry.key) == active_key {
                                    closed_active = true;
                                }
                                if Some(entry.key) == companion_key {
                                    closed_companion = true;
                                }
                                tracing::error!(
                                    key = entry.key,
                                    desired_seized,
                                    %error,
                                    "手柄独占状态切换失败，句柄已关闭并从路由移除"
                                );
                            } else {
                                tracing::warn!(
                                    key = entry.key,
                                    desired_seized,
                                    %error,
                                    "手柄独占未生效，保持共享打开"
                                );
                            }
                        }
                    }
                }

                if !closed_active && !closed_companion {
                    break;
                }
                let Some(active) = state.active.clone() else {
                    break;
                };
                if closed_active {
                    // The active link is gone: fall back to the same
                    // controller's other link (USB -> held Bluetooth, or the
                    // reverse), then to any other live controller, then none.
                    let replacement = state.pick_active(&active.identity).or_else(|| {
                        state
                            .any_identity()
                            .and_then(|identity| state.pick_active(&identity))
                    });
                    match replacement {
                        Some(new_active) => {
                            state.set_active(new_active, now);
                            self.reset_output_sequence();
                            if let Some(current) = state.active.as_ref() {
                                events.push(HidEvent::Disconnected);
                                events.push(connected_event(current));
                            }
                        }
                        None => {
                            state.active = None;
                            state.lending = false;
                            state.lent_since = None;
                            state.held = false;
                            state.moving = false;
                            events.push(HidEvent::Disconnected);
                            break;
                        }
                    }
                } else if closed_companion {
                    // The active link is still open; only its held Bluetooth
                    // twin closed. Drop the companion and tell the engine the
                    // dual-link state is gone (no Disconnected: the controller
                    // itself is still connected).
                    match state.pick_active(&active.identity) {
                        Some(new_active) => {
                            let changed = new_active.dual_link_bt != active.dual_link_bt
                                || new_active.companion_bt_key != active.companion_bt_key
                                || new_active.calibration != active.calibration
                                || new_active.active_key != active.active_key;
                            state.active = Some(new_active);
                            if changed {
                                if let Some(current) = state.active.as_ref() {
                                    events.push(connected_event(current));
                                }
                            }
                        }
                        None => {
                            state.active = None;
                            state.lending = false;
                            state.lent_since = None;
                            state.held = false;
                            state.moving = false;
                            events.push(HidEvent::Disconnected);
                            break;
                        }
                    }
                }
            }
            *self.route.lock() = build_route(state);
            events
        }

        fn process_commands(&self) {
            loop {
                let command = {
                    let mut queue = self.commands.lock();
                    queue.pop_front()
                };
                let Some(command) = command else {
                    break;
                };
                match command {
                    Command::SetPassthrough { passthrough, reply } => {
                        self.passthrough.store(passthrough, Ordering::Release);
                        let now = Instant::now();
                        let mut state = self.state.lock();
                        state.lending = false;
                        state.lent_since = None;
                        if !passthrough {
                            state.last_lend = now;
                        }
                        let events = self.sync_route(&mut state, now);
                        drop(state);
                        for event in events {
                            let _ = self.event_tx.send(event);
                        }
                        if let Some(reply) = reply {
                            let _ = reply.send(());
                        }
                    }
                }
            }
        }

        /// Once-a-minute lend to macOS's idle timer while sticks or triggers
        /// move and no button is held; take the controller back after 50 ms
        /// (or as soon as a held button is released).
        fn tick_lend(&self) {
            let now = Instant::now();
            let passthrough = self.passthrough.load(Ordering::Acquire);
            let mut state = self.state.lock();
            let mut changed = false;

            if state.lending {
                let due = state
                    .lent_since
                    .map_or(true, |since| now.duration_since(since) >= LEND_FOR);
                if due && !state.held {
                    state.lending = false;
                    state.lent_since = None;
                    changed = true;
                }
            } else if !passthrough {
                let candidate = if let Some(active) = state.active.as_ref() {
                    let active_key = active.active_key;
                    let active_seized = state
                        .devices
                        .get(&active_key)
                        .map_or(false, |entry| entry.seized);
                    let mic_quiet = state
                        .last_mic
                        .map_or(true, |last| now.duration_since(last) >= MIC_QUIET);
                    if active_seized
                        && state.moving
                        && !state.held
                        && mic_quiet
                        && now.duration_since(state.last_lend) >= LEND_EVERY
                    {
                        Some(active.transport)
                    } else {
                        None
                    }
                } else {
                    None
                };
                if let Some(transport) = candidate {
                    state.lending = true;
                    state.lent_since = Some(now);
                    state.last_lend = now;
                    changed = true;
                    tracing::debug!(?transport, "HID: 释放独占 50ms 以重置空闲计时器");
                }
            }

            let events = if changed {
                self.sync_route(&mut state, now)
            } else {
                Vec::new()
            };
            drop(state);
            for event in events {
                let _ = self.event_tx.send(event);
            }
        }

        fn on_input(&self, context: &SubscriptionCtx, report_id: u32, bytes: &[u8]) {
            if !self.running.load(Ordering::Acquire) {
                return;
            }
            let transport = context.transport;
            let key = context.key;

            // Bluetooth microphone frames are handled right here on the HID
            // thread: no event channel, no main thread, no queueing delay.
            if transport == Transport::Bluetooth && is_bt_mic_packet(bytes) {
                (self.mic_cb)(bytes);
                let mut state = self.state.lock();
                state.last_mic = Some(Instant::now());
                if state.is_bt_link(key) {
                    self.bt_reports.fetch_add(1, Ordering::Relaxed);
                }
                return;
            }

            let now = Instant::now();
            let mut state = self.state.lock();
            if transport == Transport::Bluetooth && state.is_bt_link(key) {
                self.bt_reports.fetch_add(1, Ordering::Relaxed);
            }
            let (active_transport, active_dual_link) = {
                let Some(active) = state.active.as_ref() else {
                    return;
                };
                if active.active_key != key {
                    // A held-back Bluetooth twin or a second controller: its
                    // non-microphone reports never reach the engine.
                    return;
                }
                (active.transport, active.dual_link_bt)
            };

            // A Bluetooth controller sends short 0x01 reports until feature
            // report 0x05 is read, and again after it restarts. Re-read the
            // calibration (throttled) and tell the engine about the refresh.
            if transport == Transport::Bluetooth && is_bt_short_report(report_id) {
                let should_read = state.last_short_calibration.map_or(true, |last| {
                    now.duration_since(last) >= SHORT_REPORT_CALIBRATION_RETRY
                });
                let mut refreshed = None;
                if should_read {
                    state.last_short_calibration = Some(now);
                    if let Some(calibration) = read_calibration(context.device.raw()) {
                        if let Some(entry) = state.devices.get_mut(&key) {
                            entry.calibration = calibration.clone();
                        }
                        if let Some(active) = state.active.as_mut() {
                            if active.active_key == key {
                                active.calibration = calibration.clone();
                            }
                        }
                        refreshed = Some(calibration);
                    }
                }
                let connected = refreshed.map(|calibration| HidEvent::Connected {
                    transport: active_transport,
                    dual_link_bt: active_dual_link,
                    calibration,
                });
                drop(state);
                if let Some(event) = connected {
                    let _ = self.event_tx.send(event);
                }
                let _ = self.event_tx.send(HidEvent::InputReport {
                    transport,
                    report_id,
                    bytes: bytes.to_vec(),
                });
                return;
            }

            // Track whether buttons are held and whether sticks/triggers are
            // moving, from full state reports only (USB 0x01 / BT 0x31).
            let calibration = state
                .devices
                .get(&key)
                .map(|entry| entry.calibration.clone())
                .unwrap_or_default();
            let parsed = match transport {
                Transport::Usb => parse_usb_input(report_id, bytes, &calibration),
                Transport::Bluetooth => parse_bt_input(report_id, bytes, &calibration),
            };
            if let Some(input) = parsed {
                state.held = !input.buttons.is_empty();
                state.moving = is_moving(&input);
            }
            drop(state);
            let _ = self.event_tx.send(HidEvent::InputReport {
                transport,
                report_id,
                bytes: bytes.to_vec(),
            });
        }

        fn on_device_matched(&self, device: IOHIDDeviceRef) {
            if device.is_null() || !self.running.load(Ordering::Acquire) {
                return;
            }
            let transport_name = device_string_property(device, "Transport")
                .unwrap_or_default()
                .to_ascii_lowercase();
            let transport = match transport_name.as_str() {
                "bluetooth" => Transport::Bluetooth,
                "usb" => Transport::Usb,
                other => {
                    tracing::debug!(transport = %other, "忽略未知传输方式的 DualSense");
                    return;
                }
            };
            let vendor = device_i32_property(device, "VendorID").unwrap_or(0);
            let product = device_i32_property(device, "ProductID").unwrap_or(0);
            let usage_page = device_i32_property(device, "PrimaryUsagePage").unwrap_or(0);
            let usage = device_i32_property(device, "PrimaryUsage").unwrap_or(0);
            if vendor != VENDOR_ID
                || !PRODUCT_IDS.contains(&product)
                || usage_page != USAGE_PAGE
                || usage != USAGE
            {
                return;
            }

            let key = device as usize as u64;
            {
                let state = self.state.lock();
                if state.devices.contains_key(&key) {
                    return;
                }
            }

            // Pair a cable with its Bluetooth twin by the controller's own
            // address: the Bluetooth serial number is the address; on USB it
            // lives in feature report 0x09, lowest byte first.
            let mac = match transport {
                Transport::Bluetooth => device_string_property(device, "SerialNumber")
                    .as_deref()
                    .and_then(normalize_bt_serial),
                Transport::Usb => read_pairing_address(device),
            };
            let identity = match mac.as_deref() {
                Some(mac) => format!("mac:{mac}"),
                None => format!("{}:{key:x}", transport_tag(transport)),
            };

            // Feature 0x05: parse IMU calibration and wake Bluetooth into full
            // 0x31 reports. A failed read keeps the identity calibration; the
            // short-report path above retries once reports arrive.
            let calibration = match read_calibration(device) {
                Some(calibration) => calibration,
                None => {
                    tracing::debug!(?transport, "特征报告 0x05 读取失败，使用默认 IMU 校准");
                    ImuCalibration::identity()
                }
            };

            let declared = device_i32_property(device, "MaxInputReportSize")
                .unwrap_or(DEFAULT_INPUT_BUFFER as i32);
            if declared > INPUT_BUFFER_MAX as i32 {
                tracing::warn!(declared, "输入报告尺寸过大，跳过该设备的输入订阅");
                return;
            }
            let capacity = usize::try_from(declared)
                .unwrap_or(DEFAULT_INPUT_BUFFER)
                .max(INPUT_BUFFER_MIN);
            // Re-check before allocating and registering SubscriptionCtx: a
            // duplicate match callback must never register a second callback
            // (and leak a second context) for the same device.
            if self.state.lock().devices.contains_key(&key) {
                return;
            }
            let weak_self = self.self_weak.get().cloned().unwrap_or_else(Weak::new);
            let mut context = Box::new(SubscriptionCtx {
                shared: weak_self,
                key,
                transport,
                device: unsafe { DeviceHandle::retain(device) },
                buffer: vec![0u8; capacity].into_boxed_slice(),
            });
            let buffer_ptr = context.buffer.as_mut_ptr();
            let buffer_len = context.buffer.len() as CFIndex;
            // Leak the context and its buffer: IOKit may still invoke the
            // callback after removal (see SubscriptionCtx).
            let context_ptr = Box::into_raw(context) as *mut c_void;
            unsafe {
                IOHIDDeviceRegisterInputReportCallback(
                    device,
                    buffer_ptr,
                    buffer_len,
                    Some(input_report_callback),
                    context_ptr,
                );
            }

            tracing::info!(
                ?transport,
                product = %format!("0x{product:04X}"),
                mac = ?mac,
                "DualSense 已匹配"
            );

            let now = Instant::now();
            let mut state = self.state.lock();
            state.devices.insert(
                key,
                DeviceEntry {
                    key,
                    device: unsafe { DeviceHandle::retain(device) },
                    transport,
                    identity: identity.clone(),
                    seized: false,
                    handle_open: true,
                    calibration,
                },
            );

            let events = if state.active.is_none() {
                match state.any_identity() {
                    Some(identity) => state.activate_identity(self, &identity, now),
                    None => self.sync_route(&mut state, now),
                }
            } else {
                let active_identity = state
                    .active
                    .as_ref()
                    .map(|active| active.identity.clone())
                    .unwrap_or_default();
                if active_identity == identity {
                    match state.pick_active(&identity) {
                        Some(new_active) => state.apply_new_active(self, new_active, now),
                        None => self.sync_route(&mut state, now),
                    }
                } else {
                    // A second controller while one is active: keep it open
                    // and shared, unreported, until the active one leaves.
                    self.sync_route(&mut state, now)
                }
            };
            drop(state);
            for event in events {
                let _ = self.event_tx.send(event);
            }
        }

        fn on_device_removed(&self, device: IOHIDDeviceRef) {
            if device.is_null() || !self.running.load(Ordering::Acquire) {
                return;
            }
            let key = device as usize as u64;
            let now = Instant::now();
            let mut state = self.state.lock();
            let Some(entry) = state.devices.remove(&key) else {
                return;
            };
            let old_active = state.active.clone();
            let desired_active = if let Some(active) = old_active.as_ref() {
                if active.identity == entry.identity {
                    // A link of the active controller went away: keep its
                    // other link if alive, else promote another controller.
                    state.pick_active(&active.identity).or_else(|| {
                        state
                            .any_identity()
                            .and_then(|identity| state.pick_active(&identity))
                    })
                } else {
                    // An inactive controller went away; the active one stays.
                    Some(active.clone())
                }
            } else {
                state
                    .any_identity()
                    .and_then(|identity| state.pick_active(&identity))
            };

            match (old_active.as_ref(), desired_active.as_ref()) {
                (Some(old), Some(new))
                    if old.active_key == new.active_key
                        && old.identity == new.identity
                        && old.transport == new.transport =>
                {
                    // Same live link; only companion/dual/calibration changed.
                    state.active = Some(new.clone());
                }
                (_, Some(new)) => {
                    state.set_active(new.clone(), now);
                }
                (_, None) => {
                    state.active = None;
                    state.lending = false;
                    state.lent_since = None;
                    state.held = false;
                    state.moving = false;
                }
            }

            // Re-apply seize states for the new active link (a promoted
            // companion may need releasing in passthrough mode); sync_route
            // may itself close a handle and degrade state.active further.
            let _ = self.sync_route(&mut state, now);
            if active_link_changed(old_active.as_ref(), state.active.as_ref()) {
                self.reset_output_sequence();
            }
            let events = transition_events(old_active.as_ref(), state.active.as_ref());
            drop(state);
            for event in events {
                let _ = self.event_tx.send(event);
            }
        }

        fn write_output(&self, usb_report_63: &[u8; 63]) -> Result<(), String> {
            if !self.running.load(Ordering::Acquire) {
                return Err("HID 已停止".to_string());
            }
            if usb_report_63[0] != USB_OUTPUT_REPORT_ID {
                return Err(format!(
                    "USB 输出报告 ID 应为 0x02，收到 0x{:02X}",
                    usb_report_63[0]
                ));
            }
            let _device_guard = self.device_lock.lock();
            let route = self.route.lock().clone();
            let Some(active) = route.active_device.as_ref() else {
                return Err("手柄未连接".to_string());
            };
            let result = match route.active_transport {
                Some(Transport::Usb) => unsafe {
                    IOHIDDeviceSetReport(
                        active.raw(),
                        K_IOHID_REPORT_TYPE_OUTPUT,
                        USB_OUTPUT_REPORT_ID as CFIndex,
                        usb_report_63.as_ptr(),
                        usb_report_63.len() as CFIndex,
                    )
                },
                Some(Transport::Bluetooth) => {
                    // Only Bluetooth reports consume the shared 4-bit output
                    // sequence; USB 33 ms lightbar refreshes must not advance
                    // the companion Bluetooth link's sequence.
                    let sequence = self.next_output_sequence();
                    let packet = wrap_bt_output(usb_report_63, sequence);
                    unsafe {
                        IOHIDDeviceSetReport(
                            active.raw(),
                            K_IOHID_REPORT_TYPE_OUTPUT,
                            BT_OUTPUT_REPORT_ID as CFIndex,
                            packet.as_ptr(),
                            packet.len() as CFIndex,
                        )
                    }
                }
                None => return Err("手柄未连接".to_string()),
            };
            if result == K_IORETURN_SUCCESS {
                Ok(())
            } else {
                Err(format!(
                    "写入 {:?} 输出报告失败: IOReturn=0x{:08X}",
                    route.active_transport, result as u32
                ))
            }
        }

        fn write_bt_raw(&self, report_id: u8, packet: &[u8]) -> Result<(), String> {
            if !self.running.load(Ordering::Acquire) {
                return Err("HID 已停止".to_string());
            }
            if report_id != BT_OUTPUT_REPORT_ID && report_id != BT_MIC_CONTROL_ID {
                return Err(format!(
                    "不支持的蓝牙输出报告 ID: 0x{report_id:02X}（仅支持 0x31 / 0x32）"
                ));
            }
            if packet.len() < 5 {
                return Err(format!("蓝牙输出包过短: {} 字节", packet.len()));
            }
            let _device_guard = self.device_lock.lock();
            let route = self.route.lock().clone();
            let Some(bt_device) = route.bt_writer.as_ref() else {
                return Err("当前没有可用的蓝牙写入链路".to_string());
            };
            let sequence = self.next_output_sequence();
            let mut framed = packet.to_vec();
            framed[0] = report_id;
            framed[1] = sequence << 4;
            seal_bt_packet(&mut framed);
            let result = unsafe {
                IOHIDDeviceSetReport(
                    bt_device.raw(),
                    K_IOHID_REPORT_TYPE_OUTPUT,
                    report_id as CFIndex,
                    framed.as_ptr(),
                    framed.len() as CFIndex,
                )
            };
            if result == K_IORETURN_SUCCESS {
                Ok(())
            } else {
                Err(format!(
                    "写入蓝牙 0x{report_id:02X} 输出报告失败: IOReturn=0x{:08X}",
                    result as u32
                ))
            }
        }

        fn write_bt_feature(&self, report_id: u8, packet: &[u8]) -> Result<(), String> {
            if !self.running.load(Ordering::Acquire) {
                return Err("HID 已停止".to_string());
            }
            if packet.is_empty() || packet[0] != report_id {
                return Err(format!("蓝牙特征报告 0x{report_id:02X} 格式无效"));
            }
            let _device_guard = self.device_lock.lock();
            let route = self.route.lock().clone();
            if route.active_transport != Some(Transport::Bluetooth) {
                return Err("仅蓝牙连接时支持关闭手柄电源".to_string());
            }
            let Some(bt_device) = route.active_device.as_ref() else {
                return Err("手柄未连接".to_string());
            };
            let result = unsafe {
                IOHIDDeviceSetReport(
                    bt_device.raw(),
                    K_IOHID_REPORT_TYPE_FEATURE,
                    report_id as CFIndex,
                    packet.as_ptr(),
                    packet.len() as CFIndex,
                )
            };
            if result == K_IORETURN_SUCCESS {
                Ok(())
            } else {
                Err(format!(
                    "写入蓝牙特征报告 0x{report_id:02X} 失败: IOReturn=0x{:08X}",
                    result as u32
                ))
            }
        }

        fn set_passthrough(&self, passthrough: bool) {
            // Publish immediately so the lend tick cannot start a lend while
            // the command is waiting for the HID thread; the command itself
            // performs the open/close on the run-loop thread.
            self.passthrough.store(passthrough, Ordering::Release);
            let (reply_tx, reply_rx) = mpsc::sync_channel::<()>(1);
            self.commands.lock().push_back(Command::SetPassthrough {
                passthrough,
                reply: Some(reply_tx),
            });
            if !self.running.load(Ordering::Acquire) {
                // The HID thread is stopping or already stopped. Drop the
                // queued command so its reply sender is released immediately;
                // never wait for a reply that will not come.
                self.commands.lock().clear();
                return;
            }
            // Stop the current CFRunLoopRunInMode slice so the queued command
            // is processed immediately instead of after the 10 ms timeout; the
            // loop then re-enters the run loop normally.
            {
                let guard = self.run_loop.lock();
                if let Some(address) = *guard {
                    unsafe { CFRunLoopStop(address as CFRunLoopRef) };
                }
            }
            if !self.is_hid_thread() {
                let _ = reply_rx.recv_timeout(PASSTHROUGH_TIMEOUT);
            }
        }
    }

    extern "C" fn input_report_callback(
        context: *mut c_void,
        result: IOReturn,
        _sender: *mut c_void,
        report_type: IOHIDReportType,
        report_id: u32,
        report: *mut u8,
        report_length: CFIndex,
    ) {
        if context.is_null()
            || report.is_null()
            || result != K_IORETURN_SUCCESS
            || report_type != K_IOHID_REPORT_TYPE_INPUT
            || report_length <= 0
        {
            return;
        }
        let context = unsafe { &*(context as *const SubscriptionCtx) };
        let length = report_length as usize;
        if length > context.buffer.len() {
            return;
        }
        let Some(shared) = context.shared.upgrade() else {
            return;
        };
        let bytes = unsafe { std::slice::from_raw_parts(report, length) };
        shared.on_input(context, report_id, bytes);
    }

    extern "C" fn device_matched_callback(
        context: *mut c_void,
        result: IOReturn,
        _sender: *mut c_void,
        device: IOHIDDeviceRef,
    ) {
        if context.is_null() || device.is_null() || result != K_IORETURN_SUCCESS {
            return;
        }
        let weak = unsafe { &*(context as *const Weak<Shared>) };
        let Some(shared) = weak.upgrade() else {
            return;
        };
        shared.on_device_matched(device);
    }

    extern "C" fn device_removed_callback(
        context: *mut c_void,
        _result: IOReturn,
        _sender: *mut c_void,
        device: IOHIDDeviceRef,
    ) {
        if context.is_null() || device.is_null() {
            return;
        }
        let weak = unsafe { &*(context as *const Weak<Shared>) };
        let Some(shared) = weak.upgrade() else {
            return;
        };
        shared.on_device_removed(device);
    }

    fn hid_thread_main(shared: Arc<Shared>, ready: mpsc::Sender<Result<(), String>>) {
        *shared.hid_thread_id.lock() = Some(thread::current().id());
        // The old Swift HIDThread ran at user-interactive QoS so microphone
        // frames never wait behind background work.
        let _ = unsafe { pthread_set_qos_class_self_np(QOS_CLASS_USER_INTERACTIVE, 0) };

        let manager = unsafe { IOHIDManagerCreate(ptr::null(), K_IOHID_OPTIONS_TYPE_NONE) };
        if manager.is_null() {
            *shared.run_loop.lock() = None;
            shared.running.store(false, Ordering::Release);
            let _ = ready.send(Err("无法创建 IOHIDManager".to_string()));
            return;
        }

        let mut run_loop: CFRunLoopRef = ptr::null_mut();
        let setup = (|| -> Result<(), String> {
            configure_matching(manager)?;
            // Leaked Weak context: see SubscriptionCtx for why callbacks must
            // not hold a pointer to freed memory after stop().
            let callback_context = Box::into_raw(Box::new(Arc::downgrade(&shared))) as *mut c_void;
            unsafe {
                IOHIDManagerRegisterDeviceMatchingCallback(
                    manager,
                    Some(device_matched_callback),
                    callback_context,
                );
                IOHIDManagerRegisterDeviceRemovalCallback(
                    manager,
                    Some(device_removed_callback),
                    callback_context,
                );
            }
            let current = unsafe { CFRunLoopGetCurrent() };
            if current.is_null() {
                return Err("无法取得 HID 线程的 CFRunLoop".to_string());
            }
            run_loop = current;
            *shared.run_loop.lock() = Some(current as usize);
            unsafe {
                IOHIDManagerScheduleWithRunLoop(manager, current, kCFRunLoopCommonModes);
                let result = IOHIDManagerOpen(manager, K_IOHID_OPTIONS_TYPE_NONE);
                if result != K_IORETURN_SUCCESS {
                    return Err(manager_open_error(result));
                }
            }
            Ok(())
        })();

        if let Err(error) = setup {
            unsafe {
                IOHIDManagerRegisterDeviceMatchingCallback(manager, None, ptr::null_mut());
                IOHIDManagerRegisterDeviceRemovalCallback(manager, None, ptr::null_mut());
                if !run_loop.is_null() {
                    IOHIDManagerUnscheduleFromRunLoop(manager, run_loop, kCFRunLoopCommonModes);
                    IOHIDManagerClose(manager, K_IOHID_OPTIONS_TYPE_NONE);
                }
                CFRelease(manager as CFTypeRef);
            }
            *shared.run_loop.lock() = None;
            shared.running.store(false, Ordering::Release);
            let _ = ready.send(Err(error));
            return;
        }

        if ready.send(Ok(())).is_err() {
            // The caller gave up during startup.
            shared.running.store(false, Ordering::Release);
        }

        // Each slice runs the run loop (delivering HID callbacks), then drains
        // passthrough commands and checks the 50 ms lend timer. Writes do not
        // wait for this loop: they go straight out over the retained handles.
        while shared.running.load(Ordering::Acquire) {
            shared.process_commands();
            shared.tick_lend();
            if !shared.running.load(Ordering::Acquire) {
                break;
            }
            unsafe {
                CFRunLoopRunInMode(kCFRunLoopDefaultMode, RUN_LOOP_SLICE.as_secs_f64(), 0u8);
            }
        }

        shared.running.store(false, Ordering::Release);
        // Drop pending passthrough commands first: dropping their reply
        // senders wakes any set_passthrough caller immediately instead of
        // letting it wait for the 500 ms timeout.
        shared.commands.lock().clear();

        // Strict global lock order: state -> device_lock -> route. Writes hold
        // device_lock across IOHIDDeviceSetReport, so once we own device_lock
        // no report is in flight and later writers only see the empty route.
        // Closing/releasing the manager before this would let an in-flight
        // write touch a closed or released device.
        let mut state = shared.state.lock();
        let device_guard = shared.device_lock.lock();
        state.devices.clear();
        state.active = None;
        state.lending = false;
        state.lent_since = None;
        *shared.route.lock() = RouteSnapshot::default();
        // Release state before closing the manager (a synchronous callback
        // must not deadlock on it), but keep device_lock until the manager has
        // been closed and released so no writer can slip in between.
        drop(state);
        unsafe {
            IOHIDManagerRegisterDeviceMatchingCallback(manager, None, ptr::null_mut());
            IOHIDManagerRegisterDeviceRemovalCallback(manager, None, ptr::null_mut());
            IOHIDManagerUnscheduleFromRunLoop(manager, run_loop, kCFRunLoopCommonModes);
            IOHIDManagerClose(manager, K_IOHID_OPTIONS_TYPE_NONE);
            CFRelease(manager as CFTypeRef);
        }
        drop(device_guard);
        // Catch any command enqueued while cleanup was running; dropping it
        // releases that caller's reply sender as well.
        shared.commands.lock().clear();
        *shared.run_loop.lock() = None;
    }

    pub(super) struct ManagerInner {
        shared: Arc<Shared>,
        thread: Mutex<Option<JoinHandle<()>>>,
    }

    impl ManagerInner {
        pub(super) fn start(
            event_tx: Sender<HidEvent>,
            mic_cb: Arc<dyn Fn(&[u8]) + Send + Sync>,
        ) -> Result<Self, String> {
            let shared = Arc::new(Shared {
                event_tx,
                mic_cb,
                passthrough: AtomicBool::new(false),
                running: AtomicBool::new(true),
                output_seq: AtomicU8::new(0),
                bt_reports: AtomicU64::new(0),
                state: Mutex::new(HidThreadState::new(Instant::now())),
                device_lock: Mutex::new(()),
                route: Mutex::new(RouteSnapshot::default()),
                commands: Mutex::new(VecDeque::new()),
                run_loop: Mutex::new(None),
                hid_thread_id: Mutex::new(None),
                self_weak: OnceLock::new(),
            });
            let _ = shared.self_weak.set(Arc::downgrade(&shared));

            let (ready_tx, ready_rx) = mpsc::channel::<Result<(), String>>();
            let thread_shared = Arc::clone(&shared);
            let thread = thread::Builder::new()
                .name("ds-control.hid".to_string())
                .spawn(move || hid_thread_main(thread_shared, ready_tx))
                .map_err(|error| format!("无法创建 HID 线程: {error}"))?;

            match ready_rx.recv_timeout(STARTUP_TIMEOUT) {
                Ok(Ok(())) => Ok(Self {
                    shared,
                    thread: Mutex::new(Some(thread)),
                }),
                Ok(Err(error)) => {
                    let _ = thread.join();
                    Err(error)
                }
                Err(_) => {
                    shared.running.store(false, Ordering::Release);
                    if let Some(address) = *shared.run_loop.lock() {
                        unsafe { CFRunLoopStop(address as CFRunLoopRef) };
                    }
                    let _ = thread.join();
                    Err("HID 线程启动超时或异常退出".to_string())
                }
            }
        }

        pub(super) fn write_output(&self, usb_report_63: &[u8; 63]) -> Result<(), String> {
            self.shared.write_output(usb_report_63)
        }

        pub(super) fn write_bt_raw(&self, report_id: u8, packet: &[u8]) -> Result<(), String> {
            self.shared.write_bt_raw(report_id, packet)
        }

        pub(super) fn write_bt_feature(&self, report_id: u8, packet: &[u8]) -> Result<(), String> {
            self.shared.write_bt_feature(report_id, packet)
        }

        pub(super) fn bt_report_count(&self) -> u64 {
            self.shared.bt_reports.load(Ordering::Relaxed)
        }

        pub(super) fn set_passthrough(&self, passthrough: bool) {
            self.shared.set_passthrough(passthrough);
        }

        pub(super) fn stop(&self) {
            self.shared.running.store(false, Ordering::Release);
            // Calling CFRunLoopStop while holding the mutex closes the race
            // with the HID thread clearing the pointer on exit.
            {
                let guard = self.shared.run_loop.lock();
                if let Some(address) = *guard {
                    unsafe { CFRunLoopStop(address as CFRunLoopRef) };
                }
            }
            let current = thread::current().id();
            let handle = { self.thread.lock().take() };
            if let Some(handle) = handle {
                if handle.thread().id() != current {
                    let _ = handle.join();
                } else {
                    // stop() called from the HID thread itself (e.g. a mic
                    // callback): the thread will exit on its own; keep the
                    // handle so a later Drop can join it.
                    *self.thread.lock() = Some(handle);
                }
            }
        }
    }
}
