//! macOS cursor magnification while the controller moves the pointer, plus a
//! listen-only `CGEventTap` that notices when physical mouse/trackpad control
//! resumes.
//!
//! WindowServer exposes the live pointer scale through `CGSMainConnectionID`,
//! `CGSGetCursorScale` and `CGSSetCursorScale` inside `CoreGraphics.framework`.
//! Changing that scale takes effect immediately without touching the user's
//! `com.apple.universalaccess` `mouseDriverCursorSize` preference, so System
//! Settings is never dirtied. Because the WindowServer scale is session-global
//! and outlives a process exit, [`CursorScaleController`] always restores the
//! remembered baseline on physical mouse activity, pause, passthrough,
//! disconnect, preference disable, engine cleanup and `Drop`.

use std::sync::Arc;

/// Minimum supported boost multiplier (1.0 = no change).
pub const MIN_MULTIPLIER: f32 = 1.0;
/// Maximum configurable boost multiplier in the UI.
pub const MAX_MULTIPLIER: f32 = 4.0;
/// Default linear boost multiplier (2× width and 2× height).
pub const DEFAULT_MULTIPLIER: f32 = 2.0;
/// Absolute upper bound sent to WindowServer so a large baseline cursor
/// multiplied by a high factor cannot produce an unusable pointer.
pub const MAX_CURSOR_SCALE: f32 = 8.0;
/// Tolerance above the persisted Universal Access preference before assuming
/// `CGSGetCursorScale` is temporarily inflated by macOS "Shake mouse pointer to
/// locate".
const SHAKE_INFLATION_MARGIN: f32 = 0.25;
/// Cumulative physical mouse/trackpad movement (in desktop points) required to
/// switch back to the original cursor size, filtering tiny desk vibrations.
const PHYSICAL_MOVE_THRESHOLD_PT: f64 = 6.0;

/// Backend abstraction for reading and writing the system cursor scale so the
/// state machine can be unit-tested without touching WindowServer.
pub trait CursorScaleBackend {
    /// Current live WindowServer cursor scale, if readable.
    fn current_scale(&self) -> Option<f32>;
    /// Persisted Accessibility preference (`mouseDriverCursorSize`), if set.
    fn preferred_scale(&self) -> Option<f32>;
    /// Apply a new live WindowServer cursor scale.
    fn set_scale(&self, scale: f32) -> Result<(), String>;
}

/// Real macOS WindowServer backend (no-op stub on non-macOS targets).
#[derive(Debug, Default, Clone, Copy)]
pub struct SystemCursorScale;

impl CursorScaleBackend for SystemCursorScale {
    fn current_scale(&self) -> Option<f32> {
        #[cfg(target_os = "macos")]
        {
            macos::get_cursor_scale()
        }
        #[cfg(not(target_os = "macos"))]
        {
            None
        }
    }

    fn preferred_scale(&self) -> Option<f32> {
        #[cfg(target_os = "macos")]
        {
            macos::read_preferred_cursor_scale()
        }
        #[cfg(not(target_os = "macos"))]
        {
            None
        }
    }

    fn set_scale(&self, scale: f32) -> Result<(), String> {
        #[cfg(target_os = "macos")]
        {
            macos::set_cursor_scale(scale)
        }
        #[cfg(not(target_os = "macos"))]
        {
            let _ = scale;
            Ok(())
        }
    }
}

/// Sanitize a user-configured multiplier into `[MIN_MULTIPLIER, MAX_MULTIPLIER]`.
pub fn sanitize_multiplier(multiplier: f32) -> f32 {
    if multiplier.is_finite() {
        multiplier.clamp(MIN_MULTIPLIER, MAX_MULTIPLIER)
    } else {
        DEFAULT_MULTIPLIER
    }
}

/// Pick the safest baseline cursor scale from WindowServer's live scale and the
/// persisted Universal Access preference.
///
/// If WindowServer is currently reporting a value significantly higher than the
/// persisted preference, macOS "Shake mouse pointer to locate" is likely mid-
/// animation; falling back to the persisted preference avoids saving that
/// temporary spike as the user's normal size.
fn effective_base_scale(live: Option<f32>, preferred: Option<f32>) -> f32 {
    let pref = preferred
        .filter(|v| v.is_finite() && *v >= 1.0 && *v <= MAX_CURSOR_SCALE)
        .unwrap_or(1.0);
    match live.filter(|v| v.is_finite() && *v >= 1.0 && *v <= MAX_CURSOR_SCALE) {
        Some(cur) if cur > pref + SHAKE_INFLATION_MARGIN => pref,
        Some(cur) => cur,
        None => pref,
    }
}

/// Stateful controller that enlarges the cursor while the DualSense moves the
/// pointer and restores the remembered baseline whenever control returns.
pub struct CursorScaleController<B: CursorScaleBackend = SystemCursorScale> {
    backend: B,
    saved_scale: Option<f32>,
    applied_scale: Option<f32>,
}

impl CursorScaleController<SystemCursorScale> {
    pub fn new() -> Self {
        Self::with_backend(SystemCursorScale)
    }
}

impl Default for CursorScaleController<SystemCursorScale> {
    fn default() -> Self {
        Self::new()
    }
}

impl<B: CursorScaleBackend> CursorScaleController<B> {
    pub fn with_backend(backend: B) -> Self {
        Self {
            backend,
            saved_scale: None,
            applied_scale: None,
        }
    }

    /// Whether the cursor is currently enlarged by this controller.
    pub fn is_boosted(&self) -> bool {
        self.saved_scale.is_some()
    }

    /// Enter boosted state if not already boosted.
    ///
    /// Returns `Ok(true)` if the cursor transitioned from normal to boosted,
    /// `Ok(false)` if already boosted or no magnification was needed.
    pub fn activate(&mut self, multiplier: f32) -> Result<bool, String> {
        if self.saved_scale.is_some() {
            return Ok(false);
        }
        let mult = sanitize_multiplier(multiplier);
        if mult <= 1.001 {
            return Ok(false);
        }
        let base = effective_base_scale(
            self.backend.current_scale(),
            self.backend.preferred_scale(),
        );
        let target = (base * mult).clamp(1.0, MAX_CURSOR_SCALE);
        if (target - base).abs() < 0.01 {
            return Ok(false);
        }
        self.backend.set_scale(target)?;
        self.saved_scale = Some(base);
        self.applied_scale = Some(target);
        Ok(true)
    }

    /// Apply a live preference update (toggling the feature or dragging the
    /// multiplier slider while already boosted).
    pub fn update_preferences(&mut self, enabled: bool, multiplier: f32) -> Result<(), String> {
        if !enabled {
            return self.restore();
        }
        let Some(base) = self.saved_scale else {
            return Ok(());
        };
        let mult = sanitize_multiplier(multiplier);
        if mult <= 1.001 {
            return self.restore();
        }
        let target = (base * mult).clamp(1.0, MAX_CURSOR_SCALE);
        if (target - base).abs() < 0.01 {
            return self.restore();
        }
        if self
            .applied_scale
            .is_some_and(|applied| (applied - target).abs() < 0.005)
        {
            return Ok(());
        }
        self.backend.set_scale(target)?;
        self.applied_scale = Some(target);
        Ok(())
    }

    /// Restore the remembered cursor scale, if boosted. Safe to call repeatedly.
    pub fn restore(&mut self) -> Result<(), String> {
        let Some(base) = self.saved_scale.take() else {
            return Ok(());
        };
        self.applied_scale = None;
        self.backend.set_scale(base)
    }
}

impl<B: CursorScaleBackend> Drop for CursorScaleController<B> {
    fn drop(&mut self) {
        let _ = self.restore();
    }
}

/// Listen-only monitor that detects physical mouse or trackpad input (anything
/// without [`crate::mac::input::INJECTED_EVENT_TAG`]) and invokes a callback.
///
/// While disarmed (cursor not boosted), the event-tap callback returns
/// immediately after a single relaxed atomic load so normal mouse usage pays
/// virtually zero overhead.
pub struct PhysicalMouseMonitor {
    #[cfg(target_os = "macos")]
    inner: macos::MonitorInner,
}

impl PhysicalMouseMonitor {
    /// Start the background `CGEventTap` listener thread. Fails if macOS denies
    /// event-tap creation (e.g. before Input Monitoring / Accessibility is granted).
    pub fn start(on_activity: Arc<dyn Fn() + Send + Sync>) -> Result<Self, String> {
        #[cfg(target_os = "macos")]
        {
            Ok(Self {
                inner: macos::MonitorInner::start(on_activity)?,
            })
        }
        #[cfg(not(target_os = "macos"))]
        {
            let _ = on_activity;
            Ok(Self {})
        }
    }

    /// Start watching for physical mouse/trackpad activity and reset any
    /// accumulated micro-movement from previous sessions.
    pub fn arm(&self) {
        #[cfg(target_os = "macos")]
        {
            self.inner.arm();
        }
    }

    /// Pause reporting physical mouse/trackpad activity.
    pub fn disarm(&self) {
        #[cfg(target_os = "macos")]
        {
            self.inner.disarm();
        }
    }

    /// Stop the event-tap thread and release CoreFoundation resources.
    pub fn stop(&mut self) {
        #[cfg(target_os = "macos")]
        {
            self.inner.stop();
        }
    }
}

#[cfg(target_os = "macos")]
mod macos {
    use super::PHYSICAL_MOVE_THRESHOLD_PT;
    use crate::mac::input::INJECTED_EVENT_TAG;
    use core_foundation::base::TCFType;
    use core_foundation::string::CFString;
    use core_graphics::geometry::CGPoint;
    use crossbeam_channel::bounded;
    use std::cell::Cell;
    use std::os::raw::c_void;
    use std::ptr;
    use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
    use std::sync::Arc;
    use std::thread::{self, JoinHandle};
    use tracing::debug;

    const K_CG_ERROR_SUCCESS: i32 = 0;
    const K_CF_NUMBER_FLOAT64_TYPE: i32 = 13;

    const K_CG_SESSION_EVENT_TAP: u32 = 1;
    const K_CG_HEAD_INSERT_EVENT_TAP: u32 = 0;
    const K_CG_EVENT_TAP_OPTION_LISTEN_ONLY: u32 = 1;

    const K_CG_EVENT_LEFT_MOUSE_DOWN: u32 = 1;
    const K_CG_EVENT_RIGHT_MOUSE_DOWN: u32 = 3;
    const K_CG_EVENT_MOUSE_MOVED: u32 = 5;
    const K_CG_EVENT_LEFT_MOUSE_DRAGGED: u32 = 6;
    const K_CG_EVENT_RIGHT_MOUSE_DRAGGED: u32 = 7;
    const K_CG_EVENT_SCROLL_WHEEL: u32 = 22;
    const K_CG_EVENT_OTHER_MOUSE_DOWN: u32 = 25;
    const K_CG_EVENT_OTHER_MOUSE_DRAGGED: u32 = 27;
    const K_CG_EVENT_TAP_DISABLED_BY_TIMEOUT: u32 = 0xFFFF_FFFE;
    const K_CG_EVENT_TAP_DISABLED_BY_USER_INPUT: u32 = 0xFFFF_FFFF;

    const K_CG_MOUSE_EVENT_DELTA_X: u32 = 4;
    const K_CG_MOUSE_EVENT_DELTA_Y: u32 = 5;
    const K_CG_EVENT_SOURCE_USER_DATA: u32 = 42;

    type CGEventTapCallBack = extern "C" fn(
        proxy: *mut c_void,
        event_type: u32,
        event: *mut c_void,
        user_info: *mut c_void,
    ) -> *mut c_void;

    #[link(name = "CoreGraphics", kind = "framework")]
    extern "C" {
        fn CGSMainConnectionID() -> u32;
        fn CGSGetCursorScale(cid: u32, scale: *mut f32) -> i32;
        fn CGSSetCursorScale(cid: u32, scale: f32) -> i32;
        fn CGEventTapCreate(
            tap: u32,
            place: u32,
            options: u32,
            events_of_interest: u64,
            callback: CGEventTapCallBack,
            user_info: *mut c_void,
        ) -> *mut c_void;
        fn CGEventTapEnable(tap: *mut c_void, enable: bool);
        fn CGEventGetIntegerValueField(event: *const c_void, field: u32) -> i64;
        fn CGEventGetLocation(event: *const c_void) -> CGPoint;
    }

    #[link(name = "CoreFoundation", kind = "framework")]
    extern "C" {
        static kCFRunLoopCommonModes: *const c_void;
        fn CFPreferencesCopyAppValue(key: *const c_void, application_id: *const c_void) -> *const c_void;
        fn CFGetTypeID(cf: *const c_void) -> usize;
        fn CFNumberGetTypeID() -> usize;
        fn CFNumberGetValue(number: *const c_void, the_type: i32, value_ptr: *mut c_void) -> u8;
        fn CFMachPortCreateRunLoopSource(
            allocator: *const c_void,
            port: *mut c_void,
            order: isize,
        ) -> *mut c_void;
        fn CFMachPortInvalidate(port: *mut c_void);
        fn CFRunLoopGetCurrent() -> *mut c_void;
        fn CFRunLoopAddSource(rl: *mut c_void, source: *mut c_void, mode: *const c_void);
        fn CFRunLoopRemoveSource(rl: *mut c_void, source: *mut c_void, mode: *const c_void);
        fn CFRunLoopRun();
        fn CFRunLoopStop(rl: *mut c_void);
        fn CFRunLoopWakeUp(rl: *mut c_void);
        fn CFRetain(cf: *const c_void) -> *const c_void;
        fn CFRelease(cf: *const c_void);
    }

    pub(super) fn get_cursor_scale() -> Option<f32> {
        let mut scale = 0.0f32;
        let err = unsafe {
            let cid = CGSMainConnectionID();
            CGSGetCursorScale(cid, &mut scale)
        };
        if err == K_CG_ERROR_SUCCESS && scale.is_finite() && scale > 0.0 {
            Some(scale)
        } else {
            None
        }
    }

    pub(super) fn set_cursor_scale(scale: f32) -> Result<(), String> {
        let err = unsafe {
            let cid = CGSMainConnectionID();
            CGSSetCursorScale(cid, scale)
        };
        if err == K_CG_ERROR_SUCCESS {
            Ok(())
        } else {
            Err(format!("CGSSetCursorScale({scale:.2}) failed with error {err}"))
        }
    }

    pub(super) fn read_preferred_cursor_scale() -> Option<f32> {
        let key = CFString::new("mouseDriverCursorSize");
        let app = CFString::new("com.apple.universalaccess");
        unsafe {
            let raw = CFPreferencesCopyAppValue(
                key.as_concrete_TypeRef() as *const c_void,
                app.as_concrete_TypeRef() as *const c_void,
            );
            if raw.is_null() {
                return None;
            }
            let result = if CFGetTypeID(raw) == CFNumberGetTypeID() {
                let mut value = 0.0f64;
                if CFNumberGetValue(
                    raw,
                    K_CF_NUMBER_FLOAT64_TYPE,
                    (&mut value as *mut f64) as *mut c_void,
                ) != 0
                    && value.is_finite()
                    && value > 0.0
                {
                    Some(value as f32)
                } else {
                    None
                }
            } else {
                None
            };
            CFRelease(raw);
            result
        }
    }

    struct MonitorShared {
        armed: AtomicBool,
        generation: AtomicU64,
        on_activity: Arc<dyn Fn() + Send + Sync>,
    }

    /// Thread-local context owned by the monitor thread and passed to the
    /// `CGEventTap` callback. All `Cell` fields are touched exclusively on the
    /// single `CFRunLoop` thread, so no locks are ever taken inside the tap.
    struct TapContext {
        shared: Arc<MonitorShared>,
        tap: Cell<*mut c_void>,
        seen_gen: Cell<u64>,
        accum_pt: Cell<f64>,
        last_pos: Cell<Option<(f64, f64)>>,
    }

    extern "C" fn event_tap_callback(
        _proxy: *mut c_void,
        event_type: u32,
        event: *mut c_void,
        user_info: *mut c_void,
    ) -> *mut c_void {
        if user_info.is_null() {
            return event;
        }
        let ctx = unsafe { &*(user_info as *const TapContext) };

        if event_type == K_CG_EVENT_TAP_DISABLED_BY_TIMEOUT
            || event_type == K_CG_EVENT_TAP_DISABLED_BY_USER_INPUT
        {
            let tap = ctx.tap.get();
            if !tap.is_null() {
                unsafe { CGEventTapEnable(tap, true) };
            }
            return event;
        }

        if !ctx.shared.armed.load(Ordering::Acquire) || event.is_null() {
            return event;
        }

        let tag = unsafe { CGEventGetIntegerValueField(event, K_CG_EVENT_SOURCE_USER_DATA) };
        if tag == INJECTED_EVENT_TAG {
            return event;
        }

        let cur_gen = ctx.shared.generation.load(Ordering::Acquire);
        if cur_gen != ctx.seen_gen.get() {
            ctx.seen_gen.set(cur_gen);
            ctx.accum_pt.set(0.0);
            ctx.last_pos.set(None);
        }

        let trigger = match event_type {
            K_CG_EVENT_LEFT_MOUSE_DOWN
            | K_CG_EVENT_RIGHT_MOUSE_DOWN
            | K_CG_EVENT_OTHER_MOUSE_DOWN
            | K_CG_EVENT_SCROLL_WHEEL => true,
            K_CG_EVENT_MOUSE_MOVED
            | K_CG_EVENT_LEFT_MOUSE_DRAGGED
            | K_CG_EVENT_RIGHT_MOUSE_DRAGGED
            | K_CG_EVENT_OTHER_MOUSE_DRAGGED => {
                let dx = unsafe { CGEventGetIntegerValueField(event, K_CG_MOUSE_EVENT_DELTA_X) }
                    as f64;
                let dy = unsafe { CGEventGetIntegerValueField(event, K_CG_MOUSE_EVENT_DELTA_Y) }
                    as f64;
                let loc = unsafe { CGEventGetLocation(event) };
                let prev = ctx.last_pos.replace(Some((loc.x, loc.y)));
                let delta_step = dx.hypot(dy);
                let step = if delta_step > 0.0 {
                    delta_step
                } else if let Some((px, py)) = prev {
                    (loc.x - px).hypot(loc.y - py)
                } else {
                    0.0
                };
                let accum = ctx.accum_pt.get() + step;
                ctx.accum_pt.set(accum);
                accum >= PHYSICAL_MOVE_THRESHOLD_PT
            }
            _ => false,
        };

        if trigger && ctx.shared.armed.swap(false, Ordering::AcqRel) {
            (ctx.shared.on_activity)();
        }
        event
    }

    struct SendRunLoop(*mut c_void);
    // CFRunLoopStop and CFRunLoopWakeUp are documented thread-safe in CoreFoundation.
    unsafe impl Send for SendRunLoop {}

    pub(super) struct MonitorInner {
        shared: Arc<MonitorShared>,
        run_loop: Option<SendRunLoop>,
        join: Option<JoinHandle<()>>,
    }

    impl MonitorInner {
        pub(super) fn start(on_activity: Arc<dyn Fn() + Send + Sync>) -> Result<Self, String> {
            let shared = Arc::new(MonitorShared {
                armed: AtomicBool::new(false),
                generation: AtomicU64::new(0),
                on_activity,
            });
            let (ready_tx, ready_rx) = bounded::<Result<SendRunLoop, String>>(1);
            let thread_shared = Arc::clone(&shared);
            let join = thread::Builder::new()
                .name("ds-control-mouse-monitor".to_string())
                .spawn(move || {
                    run_monitor_thread(thread_shared, ready_tx);
                })
                .map_err(|error| format!("无法启动物理鼠标监听线程: {error}"))?;

            match ready_rx.recv() {
                Ok(Ok(run_loop)) => Ok(Self {
                    shared,
                    run_loop: Some(run_loop),
                    join: Some(join),
                }),
                Ok(Err(error)) => {
                    let _ = join.join();
                    Err(error)
                }
                Err(_) => {
                    let _ = join.join();
                    Err("物理鼠标监听线程异常退出".to_string())
                }
            }
        }

        pub(super) fn arm(&self) {
            self.shared.generation.fetch_add(1, Ordering::AcqRel);
            self.shared.armed.store(true, Ordering::Release);
        }

        pub(super) fn disarm(&self) {
            self.shared.armed.store(false, Ordering::Release);
        }

        pub(super) fn stop(&mut self) {
            self.disarm();
            if let Some(SendRunLoop(rl)) = self.run_loop.take() {
                unsafe {
                    CFRunLoopStop(rl);
                    CFRunLoopWakeUp(rl);
                    CFRelease(rl as *const c_void);
                }
            }
            if let Some(join) = self.join.take() {
                let _ = join.join();
            }
        }
    }

    impl Drop for MonitorInner {
        fn drop(&mut self) {
            self.stop();
        }
    }

    fn run_monitor_thread(
        shared: Arc<MonitorShared>,
        ready_tx: crossbeam_channel::Sender<Result<SendRunLoop, String>>,
    ) {
        let mask: u64 = (1u64 << K_CG_EVENT_LEFT_MOUSE_DOWN)
            | (1u64 << K_CG_EVENT_RIGHT_MOUSE_DOWN)
            | (1u64 << K_CG_EVENT_MOUSE_MOVED)
            | (1u64 << K_CG_EVENT_LEFT_MOUSE_DRAGGED)
            | (1u64 << K_CG_EVENT_RIGHT_MOUSE_DRAGGED)
            | (1u64 << K_CG_EVENT_SCROLL_WHEEL)
            | (1u64 << K_CG_EVENT_OTHER_MOUSE_DOWN)
            | (1u64 << K_CG_EVENT_OTHER_MOUSE_DRAGGED);

        let context = Box::new(TapContext {
            shared,
            tap: Cell::new(ptr::null_mut()),
            seen_gen: Cell::new(0),
            accum_pt: Cell::new(0.0),
            last_pos: Cell::new(None),
        });
        let context_ptr = (&*context as *const TapContext) as *mut c_void;

        let tap = unsafe {
            CGEventTapCreate(
                K_CG_SESSION_EVENT_TAP,
                K_CG_HEAD_INSERT_EVENT_TAP,
                K_CG_EVENT_TAP_OPTION_LISTEN_ONLY,
                mask,
                event_tap_callback,
                context_ptr,
            )
        };
        if tap.is_null() {
            let _ = ready_tx.send(Err(
                "CGEventTapCreate 返回 NULL（可能尚未授予输入监控或辅助功能权限）".to_string(),
            ));
            return;
        }
        context.tap.set(tap);

        let source = unsafe { CFMachPortCreateRunLoopSource(ptr::null(), tap, 0) };
        if source.is_null() {
            unsafe {
                CFMachPortInvalidate(tap);
                CFRelease(tap);
            }
            let _ = ready_tx.send(Err("CFMachPortCreateRunLoopSource 返回 NULL".to_string()));
            return;
        }

        let rl = unsafe { CFRunLoopGetCurrent() };
        unsafe {
            CFRetain(rl as *const c_void);
            CFRunLoopAddSource(rl, source, kCFRunLoopCommonModes);
            CGEventTapEnable(tap, true);
        }

        if ready_tx.send(Ok(SendRunLoop(rl))).is_err() {
            unsafe {
                CFRunLoopRemoveSource(rl, source, kCFRunLoopCommonModes);
                CFMachPortInvalidate(tap);
                CFRelease(source);
                CFRelease(tap);
                CFRelease(rl as *const c_void);
            }
            return;
        }

        debug!("physical mouse event tap started");
        unsafe { CFRunLoopRun() };
        debug!("physical mouse event tap stopped");

        unsafe {
            CGEventTapEnable(tap, false);
            CFRunLoopRemoveSource(rl, source, kCFRunLoopCommonModes);
            CFMachPortInvalidate(tap);
            CFRelease(source);
            CFRelease(tap);
        }
        // `context` drops only after the tap is invalidated and removed from the run loop.
        drop(context);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::cell::RefCell;
    use std::rc::Rc;

    #[derive(Clone)]
    struct MockBackend {
        live: Rc<RefCell<Option<f32>>>,
        preferred: Rc<RefCell<Option<f32>>>,
        writes: Rc<RefCell<Vec<f32>>>,
    }

    impl MockBackend {
        fn new(live: Option<f32>, preferred: Option<f32>) -> Self {
            Self {
                live: Rc::new(RefCell::new(live)),
                preferred: Rc::new(RefCell::new(preferred)),
                writes: Rc::new(RefCell::new(Vec::new())),
            }
        }

        fn writes(&self) -> Vec<f32> {
            self.writes.borrow().clone()
        }
    }

    impl CursorScaleBackend for MockBackend {
        fn current_scale(&self) -> Option<f32> {
            *self.live.borrow()
        }

        fn preferred_scale(&self) -> Option<f32> {
            *self.preferred.borrow()
        }

        fn set_scale(&self, scale: f32) -> Result<(), String> {
            *self.live.borrow_mut() = Some(scale);
            self.writes.borrow_mut().push(scale);
            Ok(())
        }
    }

    #[test]
    fn activate_enlarges_once_and_restore_returns_original_scale() {
        let backend = MockBackend::new(Some(1.5), Some(1.5));
        let mut ctrl = CursorScaleController::with_backend(backend.clone());

        assert!(!ctrl.is_boosted());
        assert_eq!(ctrl.activate(2.0).unwrap(), true);
        assert!(ctrl.is_boosted());
        assert_eq!(backend.writes(), vec![3.0]);

        // Repeated controller moves while already boosted must not rewrite or overwrite baseline.
        assert_eq!(ctrl.activate(2.0).unwrap(), false);
        assert_eq!(backend.writes(), vec![3.0]);

        ctrl.restore().unwrap();
        assert!(!ctrl.is_boosted());
        assert_eq!(backend.writes(), vec![3.0, 1.5]);

        // Idempotent restore.
        ctrl.restore().unwrap();
        assert_eq!(backend.writes(), vec![3.0, 1.5]);
    }

    #[test]
    fn ignores_temporary_shake_to_locate_spike_when_capturing_baseline() {
        // System preference is 1.0, but Shake-to-Locate momentarily inflated WindowServer to 3.4.
        let backend = MockBackend::new(Some(3.4), Some(1.0));
        let mut ctrl = CursorScaleController::with_backend(backend.clone());

        assert_eq!(ctrl.activate(2.0).unwrap(), true);
        assert_eq!(backend.writes(), vec![2.0]);

        ctrl.restore().unwrap();
        assert_eq!(backend.writes(), vec![2.0, 1.0]);
    }

    #[test]
    fn live_multiplier_update_and_disable_adjust_or_restore_immediately() {
        let backend = MockBackend::new(Some(1.0), None);
        let mut ctrl = CursorScaleController::with_backend(backend.clone());

        assert_eq!(ctrl.activate(2.0).unwrap(), true);
        assert_eq!(backend.writes(), vec![2.0]);

        ctrl.update_preferences(true, 3.0).unwrap();
        assert!(ctrl.is_boosted());
        assert_eq!(backend.writes(), vec![2.0, 3.0]);

        // Disabling restores the saved baseline immediately.
        ctrl.update_preferences(false, 3.0).unwrap();
        assert!(!ctrl.is_boosted());
        assert_eq!(backend.writes(), vec![2.0, 3.0, 1.0]);
    }

    #[test]
    fn clamps_target_to_max_cursor_scale_and_restores_on_drop() {
        let backend = MockBackend::new(Some(3.0), Some(3.0));
        {
            let mut ctrl = CursorScaleController::with_backend(backend.clone());
            assert_eq!(ctrl.activate(4.0).unwrap(), true);
            // 3.0 * 4.0 = 12.0 -> clamped to MAX_CURSOR_SCALE (8.0)
            assert_eq!(backend.writes(), vec![MAX_CURSOR_SCALE]);
        }
        // Drop must restore 3.0 automatically.
        assert_eq!(backend.writes(), vec![MAX_CURSOR_SCALE, 3.0]);
    }

    #[test]
    fn picks_up_changed_system_scale_after_previous_restore() {
        let backend = MockBackend::new(Some(1.0), Some(1.0));
        let mut ctrl = CursorScaleController::with_backend(backend.clone());

        ctrl.activate(2.0).unwrap();
        ctrl.restore().unwrap();

        // User changes pointer size in System Settings to 1.8 between controller sessions.
        *backend.live.borrow_mut() = Some(1.8);
        *backend.preferred.borrow_mut() = Some(1.8);

        ctrl.activate(2.0).unwrap();
        ctrl.restore().unwrap();
        assert_eq!(backend.writes(), vec![2.0, 1.0, 3.6, 1.8]);
    }
}
