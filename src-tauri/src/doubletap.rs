//! Double-tap modifier shortcuts (macOS).
//!
//! `tauri-plugin-global-shortcut` registers through Carbon's
//! `RegisterEventHotKey`, which can only express modifier+key chords: it cannot
//! bind a bare modifier, and it has no notion of "tapped twice". Gestures like
//! double-Fn — what macOS itself uses for dictation — are therefore unreachable
//! through it. This watches the raw HID event stream and synthesises the
//! gesture instead.
//!
//! The tap is ListenOnly, so events are observed and never swallowed. A
//! consequence worth knowing: if the system's own double-Fn dictation is still
//! enabled, both fire. Turn it off in System Settings → Keyboard → Dictation.
//!
//! Requires Accessibility permission, the same grant text injection already
//! needs. Without it `CGEventTapCreate` returns null and we log and give up.

use std::ffi::c_void;
use std::sync::atomic::{AtomicPtr, AtomicU64, Ordering};
use std::sync::{Mutex, Once};
use std::time::Instant;

use core_foundation::base::TCFType;
use core_foundation::runloop::{kCFRunLoopCommonModes, CFRunLoop};
use core_graphics::event::{
    CGEvent, CGEventFlags, CGEventTap, CGEventTapLocation, CGEventTapOptions, CGEventTapPlacement,
    CGEventType,
};
use tauri::AppHandle;

#[link(name = "ApplicationServices", kind = "framework")]
extern "C" {
    fn CGEventTapEnable(tap: *mut c_void, enable: bool);
}

use crate::doubletap_state::TapState;

/// Modifier bits that count as "something else is held". Caps lock, numeric-pad
/// and non-coalesced are excluded: they ride along on unrelated events and would
/// poison every tap.
const RELEVANT_MODS: u64 = CGEventFlags::CGEventFlagShift.bits()
    | CGEventFlags::CGEventFlagControl.bits()
    | CGEventFlags::CGEventFlagAlternate.bits()
    | CGEventFlags::CGEventFlagCommand.bits()
    | CGEventFlags::CGEventFlagSecondaryFn.bits();

/// Armed modifier bits, or 0 when no double-tap shortcut is configured. Held in
/// an atomic so the shortcut can be changed without tearing down the run loop.
static TARGET: AtomicU64 = AtomicU64::new(0);

static START: Once = Once::new();

/// The event tap's CFMachPort, kept so the callback can re-enable the tap
/// after macOS disables it (callback timeout, secure input, sleep/wake).
static TAP_PORT: AtomicPtr<c_void> = AtomicPtr::new(std::ptr::null_mut());

static STATE: Mutex<TapState> = Mutex::new(TapState::new());

/// Parses `double:<modifier>`; returns None for ordinary chord shortcuts.
pub fn parse(hotkey: &str) -> Option<CGEventFlags> {
    let rest = hotkey.trim().strip_prefix("double:")?;
    Some(match rest.to_ascii_lowercase().as_str() {
        "fn" | "globe" => CGEventFlags::CGEventFlagSecondaryFn,
        "cmd" | "command" | "super" | "meta" => CGEventFlags::CGEventFlagCommand,
        "ctrl" | "control" => CGEventFlags::CGEventFlagControl,
        "alt" | "option" => CGEventFlags::CGEventFlagAlternate,
        "shift" => CGEventFlags::CGEventFlagShift,
        _ => return None,
    })
}

/// Arms the gesture, starting the event tap on first use. Deferred rather than
/// started at launch so users who never pick a double-tap shortcut are not
/// prompted for Accessibility.
pub fn arm(app: &AppHandle, modifier: CGEventFlags) {
    TARGET.store(modifier.bits(), Ordering::SeqCst);
    reset();
    let app = app.clone();
    START.call_once(move || spawn_tap(app));
}

/// Disarms without stopping the run loop: the callback returns immediately
/// while TARGET is 0, so re-arming later costs nothing.
pub fn disarm() {
    TARGET.store(0, Ordering::SeqCst);
    reset();
}

fn reset() {
    if let Ok(mut st) = STATE.lock() {
        *st = TapState::new();
    }
}

fn spawn_tap(app: AppHandle) {
    let spawned = std::thread::Builder::new()
        .name("opendictate-doubletap".to_string())
        .spawn(move || {
            let tap = CGEventTap::new(
                CGEventTapLocation::HID,
                CGEventTapPlacement::TailAppendEventTap,
                CGEventTapOptions::ListenOnly,
                vec![
                    CGEventType::FlagsChanged,
                    CGEventType::KeyDown,
                    CGEventType::LeftMouseDown,
                    CGEventType::RightMouseDown,
                    CGEventType::OtherMouseDown,
                ],
                |_proxy, event_type, event| {
                    handle(&app, event_type, event);
                    None
                },
            );
            let Ok(tap) = tap else {
                log::warn!(
                    "double-tap shortcut unavailable: could not create the event tap. \
                     Grant Accessibility under System Settings → Privacy & Security → \
                     Accessibility, then restart."
                );
                return;
            };
            let Ok(source) = tap.mach_port.create_runloop_source(0) else {
                log::warn!("double-tap shortcut unavailable: run loop source failed");
                return;
            };
            let run_loop = CFRunLoop::get_current();
            unsafe { run_loop.add_source(&source, kCFRunLoopCommonModes) };
            TAP_PORT.store(
                tap.mach_port.as_concrete_TypeRef() as *mut c_void,
                Ordering::SeqCst,
            );
            tap.enable();
            log::info!("double-tap listener started");
            CFRunLoop::run_current();
        });
    if let Err(e) = spawned {
        log::warn!("double-tap shortcut unavailable: {e}");
    }
}

/// Runs on the event-tap run loop. It must return fast — blocking here stalls
/// keyboard input system-wide — so firing hands off to `toggle_dictation`,
/// which spawns its own worker, and the state lock is released first.
fn handle(app: &AppHandle, event_type: CGEventType, event: &CGEvent) {
    if matches!(
        event_type,
        CGEventType::TapDisabledByTimeout | CGEventType::TapDisabledByUserInput
    ) {
        let port = TAP_PORT.load(Ordering::SeqCst);
        if !port.is_null() {
            unsafe { CGEventTapEnable(port, true) };
            reset();
            log::info!("double-tap event tap re-enabled after macOS disabled it");
        }
        return;
    }

    let target = CGEventFlags::from_bits_truncate(TARGET.load(Ordering::Relaxed));
    if target.is_empty() {
        return;
    }

    let fire = {
        let Ok(mut st) = STATE.lock() else { return };
        match event_type {
            CGEventType::KeyDown
            | CGEventType::LeftMouseDown
            | CGEventType::RightMouseDown
            | CGEventType::OtherMouseDown => {
                st.interrupt();
                false
            }
            CGEventType::FlagsChanged => {
                let flags = event.get_flags();
                let others = (flags.bits() & RELEVANT_MODS) & !target.bits();
                st.modifier_changed(flags.contains(target), others != 0, Instant::now())
            }
            _ => false,
        }
    };

    if fire {
        log::info!("double-tap gesture fired");
        crate::hotkey::toggle_dictation(app);
    }
}
