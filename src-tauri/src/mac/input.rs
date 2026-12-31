//! macOS input injection: CGEvents for the keyboard, mouse, pixel scrolling and
//! the media / volume keys.
//!
//! Every event is created from `CGEventSource(HIDSystemState)` and posted at the
//! HID event tap, matching the behaviour of the previous Swift `MacInjector`.
//! The injector keeps track of what it pressed so [`MacInputInjector::release_all`]
//! can let go of every key and mouse button, in reverse order, when the
//! controller disconnects, a profile switches or the engine pauses.
//!
//! Special care is taken for modifier keys: a bare `Fn` press is posted as a
//! `flagsChanged` event with `kCGEventFlagMaskSecondaryFn` set (and cleared on
//! release), because macOS dictation / Doubao only notice a held Fn key through
//! `flagsChanged`, never through an ordinary `keyDown`.

/// Magic `kCGEventSourceUserData` tag written to every mouse/scroll CGEvent
/// injected by [`MacInputInjector`]. The listen-only physical mouse monitor
/// ignores events carrying this tag so controller movement never trips the
/// "user switched back to a real mouse" detector.
pub const INJECTED_EVENT_TAG: i64 = 0x4453_4354_524C_0001;

/// `kCGEventFlagMaskShift`.
const FLAG_SHIFT: u64 = 0x0002_0000;
/// `kCGEventFlagMaskControl`.
const FLAG_CONTROL: u64 = 0x0004_0000;
/// `kCGEventFlagMaskAlternate`.
const FLAG_ALTERNATE: u64 = 0x0008_0000;
/// `kCGEventFlagMaskCommand`.
const FLAG_COMMAND: u64 = 0x0010_0000;
/// `kCGEventFlagMaskSecondaryFn`.
const FLAG_SECONDARY_FN: u64 = 0x0080_0000;

/// A modifier that can be advertised in an event's flags or held as its own key.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Modifier {
    Cmd,
    Shift,
    Alt,
    Ctrl,
    Fn,
}

impl Modifier {
    fn from_name(name: &str) -> Option<Self> {
        let lower = name.trim().to_ascii_lowercase();
        match lower.as_str() {
            "cmd" | "command" | "primary" | "meta" | "super" | "⌘" => Some(Self::Cmd),
            "shift" | "⇧" => Some(Self::Shift),
            "alt" | "option" | "opt" | "⌥" => Some(Self::Alt),
            "ctrl" | "control" | "⌃" => Some(Self::Ctrl),
            "fn" | "function" | "globe" | "🌐" => Some(Self::Fn),
            _ => None,
        }
    }

    /// The macOS virtual key code of the left-hand modifier key.
    fn key_code(self) -> u16 {
        match self {
            Self::Cmd => 55,   // kVK_Command / 0x37
            Self::Shift => 56, // kVK_Shift / 0x38
            Self::Alt => 58,   // kVK_Option / 0x3A
            Self::Ctrl => 59,  // kVK_Control / 0x3B
            Self::Fn => 63,    // kVK_Function / 0x3F
        }
    }

    fn flag(self) -> u64 {
        match self {
            Self::Cmd => FLAG_COMMAND,
            Self::Shift => FLAG_SHIFT,
            Self::Alt => FLAG_ALTERNATE,
            Self::Ctrl => FLAG_CONTROL,
            Self::Fn => FLAG_SECONDARY_FN,
        }
    }
}

#[cfg_attr(not(target_os = "macos"), allow(dead_code))]
fn modifier_flags(names: &[&str]) -> Result<u64, String> {
    let mut flags = 0u64;
    for name in names {
        let modifier = Modifier::from_name(name).ok_or_else(|| format!("未知修饰键: {name}"))?;
        flags |= modifier.flag();
    }
    Ok(flags)
}

/// Whether `name` is a pure modifier key name (Cmd, Shift, Alt, Ctrl, Fn).
///
/// Engine code can use this to decide whether a configured key should be held
/// as a modifier rather than tapped as a normal key.
#[allow(dead_code)]
pub fn is_modifier_key(name: &str) -> bool {
    Modifier::from_name(name).is_some()
}

/// The macOS virtual key code for a canonical key name, case-insensitively.
///
/// Recognised names: `Fn`, `Return`, `Escape`, `Space`, `Tab`, `Backspace`,
/// `Delete`, `ArrowUp/Down/Left/Right`, `Home`, `End`, `PageUp`, `PageDown`,
/// `F1`–`F12`, `A`–`Z`, `0`–`9`, `Grave`, `Minus`, `Equal`, `LeftBracket`,
/// `RightBracket`, `Backslash`, `Semicolon`, `Quote`, `Comma`, `Period`,
/// `Slash`. Returns `None` for unknown names.
#[allow(dead_code)]
pub fn mac_key_code(name: &str) -> Option<u16> {
    let trimmed = name.trim();
    if trimmed.is_empty() {
        return None;
    }
    let lower = trimmed.to_ascii_lowercase();
    let code = match lower.as_str() {
        "a" => 0,
        "s" => 1,
        "d" => 2,
        "f" => 3,
        "h" => 4,
        "g" => 5,
        "z" => 6,
        "x" => 7,
        "c" => 8,
        "v" => 9,
        "b" => 11,
        "q" => 12,
        "w" => 13,
        "e" => 14,
        "r" => 15,
        "y" => 16,
        "t" => 17,
        "1" => 18,
        "2" => 19,
        "3" => 20,
        "4" => 21,
        "6" => 22,
        "5" => 23,
        "equal" | "equals" | "=" => 24,
        "9" => 25,
        "7" => 26,
        "minus" | "-" => 27,
        "8" => 28,
        "0" => 29,
        "rightbracket" | "right_bracket" | "]" => 30,
        "o" => 31,
        "u" => 32,
        "leftbracket" | "left_bracket" | "[" => 33,
        "i" => 34,
        "p" => 35,
        "return" | "enter" => 36,
        "l" => 37,
        "j" => 38,
        "quote" | "'" => 39,
        "k" => 40,
        "semicolon" | ";" => 41,
        "backslash" | "\\" => 42,
        "comma" | "," => 43,
        "slash" | "/" => 44,
        "n" => 45,
        "m" => 46,
        "period" | "." => 47,
        "tab" => 48,
        "space" => 49,
        "grave" | "backtick" | "`" => 50,
        "backspace" => 51,
        "escape" | "esc" => 53,
        "fn" => 63,
        "f1" => 122,
        "f2" => 120,
        "f3" => 99,
        "f4" => 118,
        "f5" => 96,
        "f6" => 97,
        "f7" => 98,
        "f8" => 100,
        "f9" => 101,
        "f10" => 109,
        "f11" => 103,
        "f12" => 111,
        "home" => 115,
        "pageup" | "page_up" => 116,
        "delete" | "forwarddelete" | "forward_delete" | "del" => 117,
        "end" => 119,
        "pagedown" | "page_down" => 121,
        "arrowleft" | "arrow_left" | "left" => 123,
        "arrowright" | "arrow_right" | "right" => 124,
        "arrowdown" | "arrow_down" | "down" => 125,
        "arrowup" | "arrow_up" | "up" => 126,
        _ => return None,
    };
    Some(code)
}

/// Mouse buttons the injector can press.
#[cfg_attr(not(target_os = "macos"), allow(dead_code))]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum MouseButton {
    Left,
    Right,
    Middle,
    /// Side button 4 / M4: browser "back".
    Back,
    /// Side button 5 / M5: browser "forward".
    Forward,
}

impl MouseButton {
    fn from_name(name: &str) -> Option<Self> {
        match name.trim().to_ascii_lowercase().as_str() {
            "left" | "l" => Some(Self::Left),
            "right" | "r" => Some(Self::Right),
            "middle" | "center" | "centre" | "m" => Some(Self::Middle),
            "back" | "button4" | "m4" | "x1" => Some(Self::Back),
            "forward" | "button5" | "m5" | "x2" => Some(Self::Forward),
            _ => None,
        }
    }

    fn from_index(index: usize) -> Option<Self> {
        match index {
            0 => Some(Self::Left),
            1 => Some(Self::Right),
            2 => Some(Self::Middle),
            3 => Some(Self::Back),
            4 => Some(Self::Forward),
            _ => None,
        }
    }

    fn index(self) -> usize {
        match self {
            Self::Left => 0,
            Self::Right => 1,
            Self::Middle => 2,
            Self::Back => 3,
            Self::Forward => 4,
        }
    }

    /// The `kCGMouseEventButtonNumber` value of the button: 0 for left, 1 for
    /// right, 2 for middle, 3 for back (M4) and 4 for forward (M5).
    fn button_number(self) -> i64 {
        match self {
            Self::Left => 0,
            Self::Right => 1,
            Self::Middle => 2,
            Self::Back => 3,
            Self::Forward => 4,
        }
    }
}

/// NX_KEYTYPE_* codes used by NSSystemDefined / auxiliary-control events.
#[cfg_attr(not(target_os = "macos"), allow(dead_code))]
fn media_key_code(name: &str) -> Option<i64> {
    let normalized: String = name
        .trim()
        .chars()
        .map(|c| if c == '-' || c == ' ' { '_' } else { c })
        .collect::<String>()
        .to_ascii_lowercase();
    let code = match normalized.as_str() {
        // NX_KEYTYPE_SOUND_UP = 0, SOUND_DOWN = 1, MUTE = 7
        "volume_up" | "vol_up" | "volumeup" | "volup" => 0,
        "volume_down" | "vol_down" | "volumedown" | "voldown" => 1,
        "mute" | "volume_mute" | "vol_mute" | "volumemute" | "volmute" => 7,
        // NX_KEYTYPE_PLAY = 16, NEXT = 17, PREVIOUS = 18
        "play_pause" | "playpause" | "media_play" | "media_play_pause" | "play" => 16,
        "next" | "media_next" | "next_track" | "nexttrack" => 17,
        "prev" | "previous" | "media_prev" | "media_previous" | "prev_track" | "previoustrack" => {
            18
        }
        _ => return None,
    };
    Some(code)
}

/// Holder for the current state of the injector (only on macOS).
#[cfg(target_os = "macos")]
mod macos {
    use super::{modifier_flags, Modifier, MouseButton, INJECTED_EVENT_TAG};
    use core_graphics::display::CGDisplay;
    use core_graphics::event::{CGEvent, CGEventFlags, CGEventType, CGMouseButton, EventField};
    use core_graphics::event_source::{CGEventSource, CGEventSourceStateID};
    use core_graphics::geometry::{CGPoint, CGRect};
    use std::os::raw::c_void;
    use std::ptr;
    use std::time::{Duration, Instant};

    /// `kCGScrollEventUnitPixel`.
    const SCROLL_UNIT_PIXEL: u32 = 0;
    /// `kCGHIDEventTap`.
    const HID_EVENT_TAP: u32 = 0;
    /// `kCGEventSourceStateHIDSystemState`.
    const HID_SYSTEM_STATE: u32 = 1;
    /// `kCGEventSourceUserData`.
    const EVENT_FIELD_SOURCE_USER_DATA: u32 = 42;
    /// A press shorter than this after the previous press counts as a double click.
    const DOUBLE_CLICK_INTERVAL: Duration = Duration::from_millis(500);

    #[link(name = "CoreGraphics", kind = "framework")]
    extern "C" {
        fn CGEventCreate(source: *const c_void) -> *const c_void;
        fn CGEventGetLocation(event: *const c_void) -> CGPoint;
        fn CGEventCreateScrollWheelEvent2(
            source: *const c_void,
            units: u32,
            wheel_count: u32,
            wheel1: i32,
            wheel2: i32,
            wheel3: i32,
        ) -> *const c_void;
        fn CGEventPost(tap: u32, event: *const c_void);
        fn CGEventSourceCreate(state_id: u32) -> *mut c_void;
        fn CGEventSourceSetUserData(source: *mut c_void, user_data: i64);
        fn CGEventSetIntegerValueField(event: *const c_void, field: u32, value: i64);
        fn CFRelease(cf: *const c_void);
    }

    struct HeldKey {
        code: u16,
        modifier: Option<Modifier>,
        /// Modifier flags carried by the key-down event, repeated on key-up so
        /// chords release with consistent flags.
        flags: u64,
    }

    pub(super) struct Inner {
        source: Option<CGEventSource>,
        /// Owned raw event source used by `CGEventCreateScrollWheelEvent2`.
        scroll_source: *mut c_void,
        pointer: CGPoint,
        held_keys: Vec<HeldKey>,
        held_buttons: [bool; 5],
        click_counts: [i64; 5],
        last_button_down: [Option<Instant>; 5],
        /// Modifier flags of modifier keys currently held through `key_down`.
        current_flags: u64,
    }

    // CGEvent / CGEventSource objects are thread-safe for creation and posting;
    // the injector is only used through `&mut self`, so moving it to the engine
    // thread is sound.
    unsafe impl Send for Inner {}

    impl Drop for Inner {
        fn drop(&mut self) {
            if !self.scroll_source.is_null() {
                unsafe { CFRelease(self.scroll_source as *const c_void) };
                self.scroll_source = ptr::null_mut();
            }
        }
    }

    fn query_pointer() -> CGPoint {
        unsafe {
            let event = CGEventCreate(ptr::null());
            if event.is_null() {
                return CGPoint { x: 0.0, y: 0.0 };
            }
            let location = CGEventGetLocation(event);
            CFRelease(event);
            location
        }
    }

    /// Bounds of all active displays in the global display coordinate space.
    fn active_display_bounds() -> Vec<CGRect> {
        let Ok(ids) = CGDisplay::active_displays() else {
            return Vec::new();
        };
        ids.into_iter()
            .map(|id| CGDisplay::new(id).bounds())
            .filter(|rect| rect.size.width > 0.0 && rect.size.height > 0.0)
            .collect()
    }

    /// Keep `point` inside the union of the active display bounds. If it is
    /// outside, snap to the nearest point of the closest display so controller
    /// movement can never push the cursor off-screen.
    fn clamp_to_displays(point: CGPoint) -> CGPoint {
        let bounds = active_display_bounds();
        if bounds.is_empty() {
            return point;
        }
        let inside = |rect: &CGRect| {
            point.x >= rect.origin.x
                && point.x <= rect.origin.x + rect.size.width
                && point.y >= rect.origin.y
                && point.y <= rect.origin.y + rect.size.height
        };
        if bounds.iter().any(inside) {
            return point;
        }
        let mut best = point;
        let mut best_distance = f64::INFINITY;
        for rect in &bounds {
            let min_x = rect.origin.x;
            let max_x = rect.origin.x + rect.size.width;
            let min_y = rect.origin.y;
            let max_y = rect.origin.y + rect.size.height;
            let candidate = CGPoint {
                x: point.x.clamp(min_x, max_x),
                y: point.y.clamp(min_y, max_y),
            };
            let dx = candidate.x - point.x;
            let dy = candidate.y - point.y;
            let distance = dx * dx + dy * dy;
            if distance < best_distance {
                best_distance = distance;
                best = candidate;
            }
        }
        best
    }

    impl Inner {
        pub(super) fn new() -> Self {
            let source = CGEventSource::new(CGEventSourceStateID::HIDSystemState)
                .or_else(|_| CGEventSource::new(CGEventSourceStateID::CombinedSessionState))
                .ok();
            let scroll_source = unsafe { CGEventSourceCreate(HID_SYSTEM_STATE) };
            if !scroll_source.is_null() {
                unsafe { CGEventSourceSetUserData(scroll_source, INJECTED_EVENT_TAG) };
            }
            Self {
                source,
                scroll_source,
                pointer: query_pointer(),
                held_keys: Vec::new(),
                held_buttons: [false; 5],
                click_counts: [0; 5],
                last_button_down: [None; 5],
                current_flags: 0,
            }
        }

        fn post_key_event(
            &self,
            code: u16,
            down: bool,
            flags: u64,
            flags_changed: bool,
        ) -> Result<(), String> {
            let source = self
                .source
                .as_ref()
                .ok_or_else(|| "无法创建 CGEventSource".to_string())?
                .clone();
            let event = CGEvent::new_keyboard_event(source, code, down)
                .map_err(|_| "无法创建键盘 CGEvent".to_string())?;
            if flags_changed {
                event.set_type(CGEventType::FlagsChanged);
            }
            event.set_flags(CGEventFlags::from_bits_truncate(flags));
            if !down && !flags_changed {
                // A nil Unicode string would make CGEvent infer the layout
                // character; an explicit zero-length string clears it.
                event.set_string_from_utf16_unchecked(&[]);
            }
            event.post(core_graphics::event::CGEventTapLocation::HID);
            Ok(())
        }

        /// Remember a key as held. Pressing the same key again replaces the
        /// earlier entry so release_all releases it exactly once.
        fn remember_key(&mut self, code: u16, modifier: Option<Modifier>, flags: u64) {
            self.held_keys.retain(|held| held.code != code);
            self.held_keys.push(HeldKey {
                code,
                modifier,
                flags,
            });
        }

        pub(super) fn key_down(&mut self, key: &str, modifiers: &[&str]) -> Result<(), String> {
            if let Some(modifier) = Modifier::from_name(key) {
                self.current_flags |= modifier.flag();
                self.remember_key(modifier.key_code(), Some(modifier), self.current_flags);
                return self.post_key_event(modifier.key_code(), true, self.current_flags, true);
            }
            let code = super::mac_key_code(key).ok_or_else(|| format!("未知按键: {key}"))?;
            let extra = modifier_flags(modifiers)?;
            let flags = self.current_flags | extra;
            self.remember_key(code, None, flags);
            self.post_key_event(code, true, flags, false)
        }

        pub(super) fn key_up(&mut self, key: &str) -> Result<(), String> {
            if let Some(modifier) = Modifier::from_name(key) {
                self.current_flags &= !modifier.flag();
                self.held_keys
                    .retain(|held| held.code != modifier.key_code());
                return self.post_key_event(modifier.key_code(), false, self.current_flags, true);
            }
            let code = super::mac_key_code(key).ok_or_else(|| format!("未知按键: {key}"))?;
            let stored_flags = self
                .held_keys
                .iter()
                .rev()
                .find(|held| held.code == code)
                .map(|held| held.flags);
            self.held_keys.retain(|held| held.code != code);
            // Repeat the modifier flags from the matching key-down so chords
            // such as Cmd+A release with the same flags they went down with.
            let flags = stored_flags.unwrap_or(self.current_flags);
            self.post_key_event(code, false, flags, false)
        }

        pub(super) fn mouse_move(&mut self, dx: f64, dy: f64) -> Result<(), String> {
            // Start from the real cursor position, not a possibly stale
            // tracked point, so a physically moved mouse is never pulled back.
            let origin = query_pointer();
            let target = clamp_to_displays(CGPoint {
                x: origin.x + dx,
                y: origin.y + dy,
            });
            self.pointer = target;
            let (event_type, cg_button, other_button_number) =
                if self.held_buttons[MouseButton::Left.index()] {
                    (CGEventType::LeftMouseDragged, CGMouseButton::Left, None)
                } else if self.held_buttons[MouseButton::Right.index()] {
                    (CGEventType::RightMouseDragged, CGMouseButton::Right, None)
                } else if let Some(active) =
                    [MouseButton::Middle, MouseButton::Back, MouseButton::Forward]
                        .into_iter()
                        .find(|button| self.held_buttons[button.index()])
                {
                    (
                        CGEventType::OtherMouseDragged,
                        CGMouseButton::Center,
                        Some(active.button_number()),
                    )
                } else {
                    (CGEventType::MouseMoved, CGMouseButton::Left, None)
                };
            let source = self
                .source
                .as_ref()
                .ok_or_else(|| "无法创建 CGEventSource".to_string())?
                .clone();
            let event = CGEvent::new_mouse_event(source, event_type, target, cg_button)
                .map_err(|_| "无法创建鼠标移动 CGEvent".to_string())?;
            event.set_integer_value_field(EventField::EVENT_SOURCE_USER_DATA, INJECTED_EVENT_TAG);
            if let Some(button_number) = other_button_number {
                event.set_integer_value_field(EventField::MOUSE_EVENT_BUTTON_NUMBER, button_number);
            }
            let moved_x = target.x - origin.x;
            let moved_y = target.y - origin.y;
            event.set_integer_value_field(EventField::MOUSE_EVENT_DELTA_X, moved_x.round() as i64);
            event.set_integer_value_field(EventField::MOUSE_EVENT_DELTA_Y, moved_y.round() as i64);
            event.post(core_graphics::event::CGEventTapLocation::HID);
            Ok(())
        }

        fn mouse_event_types(button: MouseButton, down: bool) -> (CGEventType, CGMouseButton) {
            match (button, down) {
                (MouseButton::Left, true) => (CGEventType::LeftMouseDown, CGMouseButton::Left),
                (MouseButton::Left, false) => (CGEventType::LeftMouseUp, CGMouseButton::Left),
                (MouseButton::Right, true) => (CGEventType::RightMouseDown, CGMouseButton::Right),
                (MouseButton::Right, false) => (CGEventType::RightMouseUp, CGMouseButton::Right),
                (MouseButton::Middle, true) => (CGEventType::OtherMouseDown, CGMouseButton::Center),
                (MouseButton::Middle, false) => (CGEventType::OtherMouseUp, CGMouseButton::Center),
                (MouseButton::Back, true) => (CGEventType::OtherMouseDown, CGMouseButton::Center),
                (MouseButton::Back, false) => (CGEventType::OtherMouseUp, CGMouseButton::Center),
                (MouseButton::Forward, true) => {
                    (CGEventType::OtherMouseDown, CGMouseButton::Center)
                }
                (MouseButton::Forward, false) => (CGEventType::OtherMouseUp, CGMouseButton::Center),
            }
        }

        fn post_button_event(
            &self,
            button: MouseButton,
            down: bool,
            clicks: i64,
            at: CGPoint,
        ) -> Result<(), String> {
            let (event_type, cg_button) = Self::mouse_event_types(button, down);
            let source = self
                .source
                .as_ref()
                .ok_or_else(|| "无法创建 CGEventSource".to_string())?
                .clone();
            let event = CGEvent::new_mouse_event(source, event_type, at, cg_button)
                .map_err(|_| "无法创建鼠标按键 CGEvent".to_string())?;
            event.set_integer_value_field(EventField::EVENT_SOURCE_USER_DATA, INJECTED_EVENT_TAG);
            if button.button_number() >= 2 {
                event.set_integer_value_field(
                    EventField::MOUSE_EVENT_BUTTON_NUMBER,
                    button.button_number(),
                );
            }
            if clicks > 0 {
                event.set_integer_value_field(EventField::MOUSE_EVENT_CLICK_STATE, clicks);
            }
            event.post(core_graphics::event::CGEventTapLocation::HID);
            Ok(())
        }

        pub(super) fn mouse_down(&mut self, button: &str) -> Result<(), String> {
            let button =
                MouseButton::from_name(button).ok_or_else(|| format!("未知鼠标按键: {button}"))?;
            let index = button.index();
            self.pointer = query_pointer();
            let now = Instant::now();
            let clicks = match self.last_button_down[index] {
                Some(previous) if now.duration_since(previous) <= DOUBLE_CLICK_INTERVAL => {
                    self.click_counts[index] + 1
                }
                _ => 1,
            };
            self.click_counts[index] = clicks;
            self.last_button_down[index] = Some(now);
            self.held_buttons[index] = true;
            let at = self.pointer;
            self.post_button_event(button, true, clicks, at)
        }

        pub(super) fn mouse_up(&mut self, button: &str) -> Result<(), String> {
            let button =
                MouseButton::from_name(button).ok_or_else(|| format!("未知鼠标按键: {button}"))?;
            let index = button.index();
            self.pointer = query_pointer();
            self.held_buttons[index] = false;
            let clicks = self.click_counts[index].max(1);
            let at = self.pointer;
            self.post_button_event(button, false, clicks, at)
        }

        pub(super) fn scroll(&mut self, dx: f64, dy: f64) -> Result<(), String> {
            let wheel_y = dy.round() as i32;
            let wheel_x = dx.round() as i32;
            if wheel_x == 0 && wheel_y == 0 {
                return Ok(());
            }
            let source = if self.scroll_source.is_null() {
                ptr::null()
            } else {
                self.scroll_source as *const c_void
            };
            let event = unsafe {
                CGEventCreateScrollWheelEvent2(source, SCROLL_UNIT_PIXEL, 2, wheel_y, wheel_x, 0)
            };
            if event.is_null() {
                return Err("无法创建滚轮 CGEvent".to_string());
            }
            unsafe {
                CGEventSetIntegerValueField(event, EVENT_FIELD_SOURCE_USER_DATA, INJECTED_EVENT_TAG);
                CGEventPost(HID_EVENT_TAP, event);
                CFRelease(event);
            }
            Ok(())
        }

        pub(super) fn media_key(&mut self, key: &str) -> Result<(), String> {
            let code = super::media_key_code(key).ok_or_else(|| format!("未知多媒体键: {key}"))?;
            post_media_key(code)
        }

        pub(super) fn release_all(&mut self) {
            // Keys are released in the reverse of the order they went down.
            // Modifier flags are cleared one bit at a time so each
            // flagsChanged event reports the modifiers still held; ordinary
            // keys repeat the flags recorded by their key-down.
            let held = std::mem::take(&mut self.held_keys);
            let mut flags = self.current_flags;
            for held_key in held.into_iter().rev() {
                if let Some(modifier) = held_key.modifier {
                    flags &= !modifier.flag();
                    let _ = self.post_key_event(modifier.key_code(), false, flags, true);
                } else {
                    let _ = self.post_key_event(held_key.code, false, held_key.flags, false);
                }
            }
            self.current_flags = 0;

            // Buttons are released at the current pointer location, so a
            // cursor moved by the user or another device is not pulled back.
            let at = query_pointer();
            self.pointer = at;
            for index in 0..5 {
                if self.held_buttons[index] {
                    self.held_buttons[index] = false;
                    if let Some(button) = MouseButton::from_index(index) {
                        let _ = self.post_button_event(button, false, 0, at);
                    }
                }
            }
            self.click_counts = [0; 5];
            self.last_button_down = [None; 5];
        }

        pub(super) fn pointer_location(&self) -> (f64, f64) {
            (self.pointer.x, self.pointer.y)
        }
    }

    /// Opaque `CGEventRef` target used only so `objc2`'s message-send
    /// validation sees the `^{__CGEvent=}` return encoding of `-[NSEvent CGEvent]`.
    #[repr(C)]
    struct OpaqueCGEvent {
        _private: [u8; 0],
    }

    unsafe impl objc2::encode::Encode for OpaqueCGEvent {
        const ENCODING: objc2::encode::Encoding = objc2::encode::Encoding::Struct("__CGEvent", &[]);
    }

    unsafe impl objc2::encode::RefEncode for OpaqueCGEvent {
        const ENCODING_REF: objc2::encode::Encoding =
            objc2::encode::Encoding::Pointer(&<Self as objc2::encode::Encode>::ENCODING);
    }

    /// Post a media / volume key as the NSSystemDefined (subtype 8) event the
    /// physical keys produce: `data1 = key << 16 | state << 8`, with state
    /// `0xA` for key-down and `0xB` for key-up.
    fn post_media_key(code: i64) -> Result<(), String> {
        use objc2::msg_send;
        use objc2::rc::autoreleasepool;
        use objc2::runtime::{AnyClass, AnyObject};
        use objc2_foundation::NSPoint;

        let class =
            AnyClass::get("NSEvent").ok_or_else(|| "AppKit NSEvent 类不可用".to_string())?;
        autoreleasepool(|_| {
            for state in [0xau64, 0xbu64] {
                let flags = state << 8;
                let data1 = (code << 16) | ((state as i64) << 8);
                let event_object: *mut AnyObject = unsafe {
                    msg_send![
                        class,
                        otherEventWithType: 14usize,
                        location: NSPoint { x: 0.0, y: 0.0 },
                        modifierFlags: flags,
                        timestamp: 0.0f64,
                        windowNumber: 0i64,
                        context: std::ptr::null_mut::<AnyObject>(),
                        subtype: 8i16,
                        data1: data1,
                        data2: -1i64
                    ]
                };
                if event_object.is_null() {
                    return Err("NSEvent.otherEventWithType 返回 nil".to_string());
                }
                let cg_event: *mut OpaqueCGEvent = unsafe { msg_send![event_object, CGEvent] };
                if cg_event.is_null() {
                    return Err("NSEvent.CGEvent 返回 NULL".to_string());
                }
                unsafe { CGEventPost(HID_EVENT_TAP, cg_event as *const c_void) };
            }
            Ok(())
        })
    }
}

/// Stateful macOS input injector.
///
/// All methods take `&mut self` so they are serialised; the type is `Send` and
/// can live on the engine thread. It is a no-op stub on non-macOS builds.
pub struct MacInputInjector {
    #[cfg(target_os = "macos")]
    inner: macos::Inner,
}

impl MacInputInjector {
    /// Create an injector and remember where the pointer currently is.
    pub fn new() -> Self {
        #[cfg(target_os = "macos")]
        {
            Self {
                inner: macos::Inner::new(),
            }
        }
        #[cfg(not(target_os = "macos"))]
        {
            Self {}
        }
    }

    /// Press a key. `modifiers` is any combination of `cmd`, `shift`, `alt`,
    /// `ctrl`, `fn` (case-insensitive) and is ORed with modifier keys currently
    /// held through `key_down`.
    ///
    /// A pure modifier key (`Fn`, `cmd`, `shift`, `alt`, `ctrl`) is sent as a
    /// `flagsChanged` event; in particular `key_down("Fn", &[])` sets
    /// `kCGEventFlagMaskSecondaryFn`.
    pub fn key_down(&mut self, key: &str, modifiers: &[&str]) -> Result<(), String> {
        #[cfg(target_os = "macos")]
        {
            self.inner.key_down(key, modifiers)
        }
        #[cfg(not(target_os = "macos"))]
        {
            let _ = (key, modifiers);
            Err(unsupported())
        }
    }

    /// Release a key. For an ordinary key the event carries the modifiers still
    /// held and has its layout text cleared; for a modifier it clears that
    /// modifier's flag in a `flagsChanged` event.
    pub fn key_up(&mut self, key: &str) -> Result<(), String> {
        #[cfg(target_os = "macos")]
        {
            self.inner.key_up(key)
        }
        #[cfg(not(target_os = "macos"))]
        {
            let _ = key;
            Err(unsupported())
        }
    }

    /// Move the pointer by a relative amount in desktop points. Posts
    /// `mouseMoved`, or the matching dragged event while a button is held, with
    /// `mouseEventDeltaX/Y` set to the rounded movement.
    pub fn mouse_move(&mut self, dx: f64, dy: f64) -> Result<(), String> {
        #[cfg(target_os = "macos")]
        {
            self.inner.mouse_move(dx, dy)
        }
        #[cfg(not(target_os = "macos"))]
        {
            let _ = (dx, dy);
            Err(unsupported())
        }
    }

    /// Press a mouse button: `left`, `right`, `middle`, `back` or `forward`
    /// (also accepting `button4`/`m4`/`x1` and `button5`/`m5`/`x2`). Maintains
    /// the click count so two presses within 500 ms become a double click.
    pub fn mouse_down(&mut self, button: &str) -> Result<(), String> {
        #[cfg(target_os = "macos")]
        {
            self.inner.mouse_down(button)
        }
        #[cfg(not(target_os = "macos"))]
        {
            let _ = button;
            Err(unsupported())
        }
    }

    /// Release a mouse button at the tracked pointer location.
    pub fn mouse_up(&mut self, button: &str) -> Result<(), String> {
        #[cfg(target_os = "macos")]
        {
            self.inner.mouse_up(button)
        }
        #[cfg(not(target_os = "macos"))]
        {
            let _ = button;
            Err(unsupported())
        }
    }

    /// Pixel-level scroll: `dx` is horizontal, `dy` is vertical (positive
    /// scrolls up / left as macOS expects for wheel1 = dy, wheel2 = dx).
    pub fn scroll(&mut self, dx: f64, dy: f64) -> Result<(), String> {
        #[cfg(target_os = "macos")]
        {
            self.inner.scroll(dx, dy)
        }
        #[cfg(not(target_os = "macos"))]
        {
            let _ = (dx, dy);
            Err(unsupported())
        }
    }

    /// Send a media / volume key: `play_pause`, `next`, `prev`, `volume_up`,
    /// `volume_down`, `mute` (config names `media_play`, `media_next`,
    /// `media_prev`, `volume_mute` are accepted too).
    pub fn media_key(&mut self, key: &str) -> Result<(), String> {
        #[cfg(target_os = "macos")]
        {
            self.inner.media_key(key)
        }
        #[cfg(not(target_os = "macos"))]
        {
            let _ = key;
            Err(unsupported())
        }
    }

    /// Release every key (in reverse order) and every mouse button this
    /// injector still holds. Safe to call at any time; errors are ignored.
    pub fn release_all(&mut self) {
        #[cfg(target_os = "macos")]
        {
            self.inner.release_all();
        }
    }

    /// The last pointer location tracked by the injector, in desktop points.
    #[allow(dead_code)]
    pub fn pointer_location(&self) -> (f64, f64) {
        #[cfg(target_os = "macos")]
        {
            self.inner.pointer_location()
        }
        #[cfg(not(target_os = "macos"))]
        {
            (0.0, 0.0)
        }
    }
}

impl Default for MacInputInjector {
    fn default() -> Self {
        Self::new()
    }
}

#[cfg(not(target_os = "macos"))]
fn unsupported() -> String {
    "输入注入仅在 macOS 上可用".to_string()
}

#[cfg(test)]
mod tests {
    use super::MouseButton;

    #[test]
    fn from_name_maps_side_button_aliases_case_insensitively() {
        assert_eq!(MouseButton::from_name("left"), Some(MouseButton::Left));
        assert_eq!(MouseButton::from_name("RIGHT"), Some(MouseButton::Right));
        assert_eq!(MouseButton::from_name("Middle"), Some(MouseButton::Middle));

        for name in ["back", "Back", "BUTTON4", "button4", "m4", "M4", "x1", "X1"] {
            assert_eq!(
                MouseButton::from_name(name),
                Some(MouseButton::Back),
                "{name}"
            );
        }
        for name in [
            "forward", "Forward", "BUTTON5", "button5", "m5", "M5", "x2", "X2",
        ] {
            assert_eq!(
                MouseButton::from_name(name),
                Some(MouseButton::Forward),
                "{name}"
            );
        }
        assert_eq!(MouseButton::from_name("button6"), None);
        assert_eq!(MouseButton::from_name(""), None);
    }

    #[test]
    fn index_and_button_number_follow_cg_mouse_button_order() {
        let expected = [
            (MouseButton::Left, 0usize, 0i64),
            (MouseButton::Right, 1, 1),
            (MouseButton::Middle, 2, 2),
            (MouseButton::Back, 3, 3),
            (MouseButton::Forward, 4, 4),
        ];
        for (button, index, number) in expected {
            assert_eq!(button.index(), index);
            assert_eq!(button.button_number(), number);
            assert_eq!(MouseButton::from_index(index), Some(button));
        }
        assert_eq!(MouseButton::from_index(5), None);
    }
}
