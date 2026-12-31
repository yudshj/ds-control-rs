//! The L1 shortcut HUD window.
//!
//! Tauri creates a hidden `overlay` window whose only job is to load the page. Its WKWebView
//! is moved into an `NSPanel` owned here, because only a non-activating panel can appear over
//! other apps' full-screen spaces without taking focus. The Tauri window itself must never be
//! shown: `show()` calls `makeKeyAndOrderFront:`.

/// Tauri window label.
pub const OVERLAY_LABEL: &str = "overlay";

#[cfg(target_os = "macos")]
pub use imp::{arm, conceal, install, order_out, reveal};

#[cfg(target_os = "macos")]
mod imp {
    use std::cell::RefCell;

    use block2::RcBlock;
    use objc2::rc::Retained;
    use objc2::runtime::Bool;
    use objc2::{declare_class, msg_send, msg_send_id, mutability, ClassType, DeclaredClass};
    use objc2_app_kit::{
        NSAnimatablePropertyContainer, NSAnimationContext, NSAppearance,
        NSAppearanceCustomization, NSAppearanceNameVibrantDark, NSAutoresizingMaskOptions,
        NSBackingStoreType, NSBezierPath, NSColor, NSEvent, NSImage, NSImageResizingMode,
        NSPanel, NSScreen, NSStatusWindowLevel, NSView, NSVisualEffectBlendingMode,
        NSVisualEffectMaterial, NSVisualEffectState, NSVisualEffectView,
        NSWindowAnimationBehavior, NSWindowCollectionBehavior, NSWindowStyleMask,
    };
    use objc2_foundation::{
        MainThreadMarker, NSEdgeInsets, NSPoint, NSRect, NSSize,
    };
    use objc2_quartz_core::CAMediaTimingFunction;
    use tauri::{AppHandle, Manager};
    use tracing::warn;

    use super::OVERLAY_LABEL;

    // Geometry, in points. `ui/src/overlay/overlay.css` uses the same numbers.
    const PANEL_W: f64 = 620.0;
    const PANEL_H: f64 = 188.0;
    const EXTRA_PAD: f64 = 10.0;
    const EXTRA_ROW_H: f64 = 30.0;
    const RADIUS: f64 = 22.0;
    /// Transparent room around the panel for the CSS shadow and glow.
    const MARGIN_X: f64 = 40.0;
    const MARGIN_TOP: f64 = 28.0;
    const MARGIN_BOTTOM: f64 = 52.0;
    /// Distance from the panel to the bottom of the visible frame (above the Dock).
    const BOTTOM_GAP: f64 = 36.0;
    const RISE: f64 = 10.0;

    const ENTER_SECS: f64 = 0.14;
    const EXIT_SECS: f64 = 0.10;

    declare_class!(
        struct HudPanel;

        unsafe impl ClassType for HudPanel {
            type Super = NSPanel;
            type Mutability = mutability::MainThreadOnly;
            const NAME: &'static str = "DSControlHudPanel";
        }

        impl DeclaredClass for HudPanel {}

        unsafe impl HudPanel {
            #[method(canBecomeKeyWindow)]
            fn can_become_key_window(&self) -> bool {
                false
            }

            #[method(canBecomeMainWindow)]
            fn can_become_main_window(&self) -> bool {
                false
            }
        }
    );

    struct Hud {
        panel: Retained<HudPanel>,
        material: Retained<NSVisualEffectView>,
        /// Resting frame of the current presentation.
        rest: NSRect,
    }

    thread_local! {
        /// AppKit objects stay on the main thread.
        static HUD: RefCell<Option<Hud>> = const { RefCell::new(None) };
    }

    fn panel_height(extra_rows: usize) -> f64 {
        if extra_rows == 0 {
            PANEL_H
        } else {
            PANEL_H + EXTRA_PAD + EXTRA_ROW_H * extra_rows as f64
        }
    }

    /// Bottom centre of the screen under the pointer. AppKit coordinates, origin bottom-left.
    fn resting_frame(mtm: MainThreadMarker, height: f64) -> Option<NSRect> {
        let pointer = unsafe { NSEvent::mouseLocation() };
        let screens = NSScreen::screens(mtm);
        let under_pointer = screens.iter().find(|screen| {
            let f = screen.frame();
            // Half-open on x, closed at the top: the pointer reaches `maxY` at the top edge.
            pointer.x >= f.origin.x
                && pointer.x < f.origin.x + f.size.width
                && pointer.y > f.origin.y
                && pointer.y <= f.origin.y + f.size.height
        }).or_else(|| {
            // Inclusive fallback so pointers resting on a secondary display's bottom/right edge
            // stay on that display instead of jumping back to the primary screen.
            screens.iter().find(|screen| {
                let f = screen.frame();
                pointer.x >= f.origin.x
                    && pointer.x <= f.origin.x + f.size.width
                    && pointer.y >= f.origin.y
                    && pointer.y <= f.origin.y + f.size.height
            })
        });
        let area = under_pointer.or_else(|| screens.iter().next())?.visibleFrame();
        let width = PANEL_W + 2.0 * MARGIN_X;
        Some(NSRect::new(
            NSPoint::new(
                (area.origin.x + (area.size.width - width) / 2.0).round(),
                (area.origin.y + BOTTOM_GAP - MARGIN_BOTTOM).round(),
            ),
            NSSize::new(width, height + MARGIN_TOP + MARGIN_BOTTOM),
        ))
    }

    fn lowered(frame: NSRect) -> NSRect {
        NSRect::new(NSPoint::new(frame.origin.x, frame.origin.y - RISE), frame.size)
    }

    /// Stretchable rounded rectangle, so the behind-window blur has real rounded corners.
    fn corner_mask() -> Retained<NSImage> {
        let side = RADIUS * 2.0 + 1.0;
        let draw = RcBlock::new(|rect: NSRect| -> Bool {
            unsafe {
                NSColor::blackColor().set();
                NSBezierPath::bezierPathWithRoundedRect_xRadius_yRadius(rect, RADIUS, RADIUS)
                    .fill();
            }
            Bool::YES
        });
        unsafe {
            let image = NSImage::imageWithSize_flipped_drawingHandler(
                NSSize::new(side, side),
                false,
                &draw,
            );
            image.setCapInsets(NSEdgeInsets {
                top: RADIUS,
                left: RADIUS,
                bottom: RADIUS,
                right: RADIUS,
            });
            image.setResizingMode(NSImageResizingMode::Stretch);
            image
        }
    }

    /// `webview` must be the live WKWebView of the overlay window.
    fn build(mtm: MainThreadMarker, webview: Retained<NSView>) -> Hud {
        let height = panel_height(0);
        let size = NSSize::new(
            PANEL_W + 2.0 * MARGIN_X,
            height + MARGIN_TOP + MARGIN_BOTTOM,
        );
        let frame = NSRect::new(NSPoint::new(0.0, 0.0), size);
        unsafe {
            let this = mtm.alloc::<HudPanel>().set_ivars(());
            let panel: Retained<HudPanel> = msg_send_id![
                super(this),
                initWithContentRect: frame,
                styleMask: NSWindowStyleMask::Borderless | NSWindowStyleMask::NonactivatingPanel,
                backing: NSBackingStoreType::NSBackingStoreBuffered,
                defer: false
            ];
            panel.setReleasedWhenClosed(false);
            panel.setFloatingPanel(true);
            panel.setBecomesKeyOnlyIfNeeded(true);
            panel.setHidesOnDeactivate(false);
            panel.setCanHide(false);
            panel.setIgnoresMouseEvents(true);
            panel.setLevel(NSStatusWindowLevel);
            panel.setCollectionBehavior(
                NSWindowCollectionBehavior::CanJoinAllSpaces
                    | NSWindowCollectionBehavior::FullScreenAuxiliary
                    | NSWindowCollectionBehavior::Stationary
                    | NSWindowCollectionBehavior::IgnoresCycle,
            );
            panel.setAnimationBehavior(NSWindowAnimationBehavior::None);
            panel.setOpaque(false);
            panel.setBackgroundColor(Some(&NSColor::clearColor()));
            panel.setHasShadow(false);
            panel.setAlphaValue(0.0);

            let content = NSView::initWithFrame(mtm.alloc(), frame);
            let material = NSVisualEffectView::initWithFrame(
                mtm.alloc(),
                NSRect::new(
                    NSPoint::new(MARGIN_X, MARGIN_BOTTOM),
                    NSSize::new(PANEL_W, height),
                ),
            );
            material.setMaterial(NSVisualEffectMaterial::HUDWindow);
            material.setBlendingMode(NSVisualEffectBlendingMode::BehindWindow);
            material.setState(NSVisualEffectState::Active);
            if let Some(dark) = NSAppearance::appearanceNamed(NSAppearanceNameVibrantDark) {
                material.setAppearance(Some(&dark));
            }
            material.setMaskImage(Some(&corner_mask()));
            content.addSubview(&material);

            webview.removeFromSuperview();
            webview.setFrame(frame);
            webview.setAutoresizingMask(
                NSAutoresizingMaskOptions::NSViewWidthSizable
                    | NSAutoresizingMaskOptions::NSViewHeightSizable,
            );
            content.addSubview(&webview);
            panel.setContentView(Some(&content));
            Hud {
                panel,
                material,
                rest: frame,
            }
        }
    }

    /// Move the panel to `frame` and `alpha`. A zero duration also cancels a running animation.
    fn animate(panel: &HudPanel, frame: NSRect, alpha: f64, seconds: f64, curve: [f32; 4]) {
        unsafe {
            NSAnimationContext::beginGrouping();
            let context = NSAnimationContext::currentContext();
            context.setDuration(seconds);
            let timing = CAMediaTimingFunction::functionWithControlPoints(
                curve[0], curve[1], curve[2], curve[3],
            );
            // objc2-app-kit 0.2 has no binding for this setter.
            let _: () = msg_send![&context, setTimingFunction: &*timing];
            let target = panel.animator();
            target.setFrame_display(frame, true);
            target.setAlphaValue(alpha);
            NSAnimationContext::endGrouping();
        }
    }

    fn with_hud(app: &AppHandle, work: impl FnOnce(&mut Hud, MainThreadMarker) + Send + 'static) {
        let result = app.run_on_main_thread(move || {
            let Some(mtm) = MainThreadMarker::new() else {
                return;
            };
            HUD.with_borrow_mut(|hud| {
                if let Some(hud) = hud {
                    work(hud, mtm);
                }
            });
        });
        if let Err(error) = result {
            warn!(%error, "could not reach the main thread for the L1 HUD");
        }
    }

    /// Adopt the overlay window's webview. Call once from `setup`.
    pub fn install(app: &AppHandle) -> tauri::Result<()> {
        let Some(window) = app.get_webview_window(OVERLAY_LABEL) else {
            warn!("no overlay window configured; the L1 HUD is disabled");
            return Ok(());
        };
        window.with_webview(|platform| {
            let Some(mtm) = MainThreadMarker::new() else {
                return;
            };
            // SAFETY: Tauri hands out the live WKWebView, an NSView subclass, on the main thread.
            let view = unsafe { Retained::retain(platform.inner().cast::<NSView>()) };
            if let Some(view) = view {
                HUD.with_borrow_mut(|hud| *hud = Some(build(mtm, view)));
            }
        })
    }

    /// Put the invisible panel on the pointer's screen so the page renders ahead of the reveal.
    pub fn arm(app: &AppHandle, extra_rows: usize) {
        with_hud(app, move |hud, mtm| {
            let height = panel_height(extra_rows);
            let Some(rest) = resting_frame(mtm, height) else {
                return;
            };
            hud.rest = rest;
            animate(&hud.panel, lowered(rest), 0.0, 0.0, [0.0, 0.0, 1.0, 1.0]);
            unsafe {
                hud.material.setFrame(NSRect::new(
                    NSPoint::new(MARGIN_X, MARGIN_BOTTOM),
                    NSSize::new(PANEL_W, height),
                ));
                hud.panel.orderFrontRegardless();
            }
        });
    }

    pub fn reveal(app: &AppHandle) {
        with_hud(app, |hud, _| {
            animate(&hud.panel, hud.rest, 1.0, ENTER_SECS, [0.16, 1.0, 0.3, 1.0]);
        });
    }

    /// Fade out in place; the engine calls [`order_out`] when the fade is over.
    pub fn conceal(app: &AppHandle) {
        with_hud(app, |hud, _| {
            animate(&hud.panel, hud.rest, 0.0, EXIT_SECS, [0.4, 0.0, 1.0, 1.0]);
        });
    }

    pub fn order_out(app: &AppHandle) {
        with_hud(app, |hud, _| hud.panel.orderOut(None));
    }
}

#[cfg(not(target_os = "macos"))]
pub fn install(_app: &tauri::AppHandle) -> tauri::Result<()> {
    Ok(())
}

#[cfg(not(target_os = "macos"))]
pub fn arm(_app: &tauri::AppHandle, _extra_rows: usize) {}

#[cfg(not(target_os = "macos"))]
pub fn reveal(_app: &tauri::AppHandle) {}

#[cfg(not(target_os = "macos"))]
pub fn conceal(_app: &tauri::AppHandle) {}

#[cfg(not(target_os = "macos"))]
pub fn order_out(_app: &tauri::AppHandle) {}
