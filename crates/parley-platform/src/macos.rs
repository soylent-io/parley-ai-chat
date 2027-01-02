//! macOS application hooks (Dock reopen, app-menu entries), focus hand-back and
//! screen lookup.
//!
//! winit owns the `NSApplicationDelegate` and does not expose the reopen and
//! terminate callbacks, so the methods are added to its delegate class at runtime.
#![allow(unsafe_code)]

use crate::display::Area;
use std::ffi::CString;
use std::sync::OnceLock;
use std::sync::atomic::{AtomicBool, AtomicI32, Ordering};

use objc2::ClassType;
use objc2::encode::{Encode, EncodeReturn};
use objc2::ffi;
use objc2::runtime::{AnyClass, AnyObject, Bool, Sel};
use objc2::sel;
use objc2_app_kit::{
    NSApplication, NSApplicationActivationOptions, NSMenuItem, NSRequestUserAttentionType,
    NSRunningApplication, NSScreen, NSWorkspace,
};
use objc2_foundation::{MainThreadMarker, NSProcessInfo, NSRect, NSString};

/// Events forwarded from the application delegate.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AppEvent {
    /// The user clicked the Dock icon (`applicationShouldHandleReopen:hasVisibleWindows:`).
    Reopen,
    /// Quit was requested by the app menu, Dock or logout (`applicationShouldTerminate:`).
    /// Answer with [`reply_to_terminate`] once shutdown work is done.
    TerminateRequested,
    /// "About" in the app menu.
    About,
    /// "Settings…" in the app menu, see [`add_settings_menu_item`].
    Settings,
}

/// `NSTerminateLater`
const TERMINATE_LATER: usize = 2;
const WINIT_DELEGATE_CLASS: &str = "WinitApplicationDelegate";

type Handler = Box<dyn Fn(AppEvent) + Send + Sync>;
static HANDLER: OnceLock<Handler> = OnceLock::new();

fn emit(event: AppEvent) {
    if let Some(handler) = HANDLER.get() {
        handler(event);
    }
}

extern "C" fn should_handle_reopen(_: &AnyObject, _: Sel, _: &AnyObject, _: Bool) -> Bool {
    emit(AppEvent::Reopen);
    Bool::YES
}

extern "C" fn should_terminate(_: &AnyObject, _: Sel, _: &AnyObject) -> usize {
    emit(AppEvent::TerminateRequested);
    TERMINATE_LATER
}

extern "C" fn show_about(_: &AnyObject, _: Sel, _: *const AnyObject) {
    emit(AppEvent::About);
}

extern "C" fn show_settings(_: &AnyObject, _: Sel, _: *const AnyObject) {
    emit(AppEvent::Settings);
}

/// Adds `imp` for `sel` to `class`. `types` is the Objective-C type encoding.
///
/// # Safety
/// `imp` must be an `extern "C"` function whose signature matches `types`.
unsafe fn add_method(class: &AnyClass, sel: Sel, imp: ffi::IMP, types: &str) {
    let types = CString::new(types).expect("encoding has no NUL");
    // SAFETY: valid class, selector and NUL-terminated encoding; the caller
    // guarantees the IMP matches the encoding.
    let added = unsafe {
        ffi::class_addMethod(
            std::ptr::from_ref(class).cast_mut().cast(),
            sel.as_ptr().cast(),
            imp,
            types.as_ptr(),
        )
    };
    if added == ffi::NO {
        tracing::warn!(?sel, "class already implements method; hook skipped");
    }
}

/// Adds the hooks to winit's application delegate and names the app menu's entries
/// after `name`. Call once, after the event loop exists and before it runs (e.g. from
/// iced's boot).
pub fn install_app_hooks(name: &str, handler: impl Fn(AppEvent) + Send + Sync + 'static) {
    if HANDLER.set(Box::new(handler)).is_err() {
        return;
    }
    // winit takes it for the menu. Only an app bundle has the right one.
    // SAFETY: documented NSProcessInfo method, called on the main thread.
    unsafe { NSProcessInfo::processInfo().setProcessName(&NSString::from_str(name)) };
    replace_about_panel();
    let Some(class) = AnyClass::get(WINIT_DELEGATE_CLASS) else {
        tracing::warn!("winit application delegate not found; Dock reopen and Quit hooks disabled");
        return;
    };
    let (obj, sel_, b, usize_) = (
        <&AnyObject>::ENCODING,
        Sel::ENCODING,
        Bool::ENCODING,
        usize::ENCODING,
    );
    // SAFETY: each IMP is transmuted from an `extern "C"` fn with exactly the
    // argument and return types named in its encoding.
    unsafe {
        add_method(
            class,
            sel!(applicationShouldHandleReopen:hasVisibleWindows:),
            Some(std::mem::transmute::<
                extern "C" fn(&AnyObject, Sel, &AnyObject, Bool) -> Bool,
                unsafe extern "C" fn(),
            >(should_handle_reopen)),
            &format!("{b}{obj}{sel_}{obj}{b}"),
        );
        add_method(
            class,
            sel!(applicationShouldTerminate:),
            Some(std::mem::transmute::<
                extern "C" fn(&AnyObject, Sel, &AnyObject) -> usize,
                unsafe extern "C" fn(),
            >(should_terminate)),
            &format!("{usize_}{obj}{sel_}{obj}"),
        );
    }
}

/// Of an action: `extern "C" fn(&AnyObject, Sel, *const AnyObject)`.
fn action_types() -> String {
    format!(
        "{}{}{}{}",
        <()>::ENCODING_RETURN,
        <&AnyObject>::ENCODING,
        Sel::ENCODING,
        <*const AnyObject>::ENCODING
    )
}

/// Adds "Settings…" with Cmd-, to the app menu where macOS apps have it. winit makes
/// the menu when the event loop starts: does nothing before that, off the main thread
/// and when called again.
pub fn add_settings_menu_item() {
    static DONE: AtomicBool = AtomicBool::new(false);
    let Some(mtm) = MainThreadMarker::new() else {
        return;
    };
    if DONE.load(Ordering::Relaxed) {
        return;
    }
    // SAFETY: documented AppKit methods, called on the main thread; the indices are in
    // range. The IMP is an `extern "C"` fn of the type that `action_types` names.
    unsafe {
        let menu = NSApplication::sharedApplication(mtm)
            .mainMenu()
            .and_then(|bar| bar.itemAtIndex(0))
            .and_then(|item| item.submenu());
        // "About" and a separator come first.
        let Some(menu) = menu.filter(|menu| menu.numberOfItems() >= 2) else {
            return;
        };
        DONE.store(true, Ordering::Relaxed);
        let action = sel!(parleyShowSettings:);
        add_method(
            NSApplication::class(),
            action,
            Some(std::mem::transmute::<
                extern "C" fn(&AnyObject, Sel, *const AnyObject),
                unsafe extern "C" fn(),
            >(show_settings)),
            &action_types(),
        );
        let settings = NSMenuItem::initWithTitle_action_keyEquivalent(
            mtm.alloc(),
            &NSString::from_str("Settings…"),
            Some(action),
            &NSString::from_str(","),
        );
        menu.insertItem_atIndex(&settings, 2);
        menu.insertItem_atIndex(&NSMenuItem::separatorItem(mtm), 3);
    }
}

/// The menu entry of winit opens the system's panel, which lacks the licences.
fn replace_about_panel() {
    let types = CString::new(action_types()).expect("encoding has no NUL");
    // SAFETY: valid class, selector and NUL-terminated encoding; the IMP is an
    // `extern "C"` fn with exactly the argument and return types named in it.
    unsafe {
        ffi::class_replaceMethod(
            std::ptr::from_ref(NSApplication::class()).cast_mut().cast(),
            sel!(orderFrontStandardAboutPanel:).as_ptr().cast(),
            Some(std::mem::transmute::<
                extern "C" fn(&AnyObject, Sel, *const AnyObject),
                unsafe extern "C" fn(),
            >(show_about)),
            types.as_ptr(),
        );
    }
}

/// Lets a pending [`AppEvent::TerminateRequested`] proceed; the process then exits.
pub fn reply_to_terminate() {
    let Some(mtm) = MainThreadMarker::new() else {
        tracing::error!("reply_to_terminate called off the main thread");
        return;
    };
    // SAFETY: documented NSApplication method, called on the main thread.
    unsafe { NSApplication::sharedApplication(mtm).replyToApplicationShouldTerminate(true) };
}

static PREVIOUS_APP: AtomicI32 = AtomicI32::new(0);

fn frontmost_app() -> i32 {
    // SAFETY: NSWorkspace queries are thread-safe.
    unsafe {
        NSWorkspace::sharedWorkspace()
            .frontmostApplication()
            .map_or(0, |app| app.processIdentifier())
    }
}

fn is_other_app(pid: i32) -> bool {
    pid > 0 && pid != std::process::id().cast_signed()
}

/// The process ID of the app in front, unless it is this one.
pub fn other_app_in_front() -> Option<i32> {
    Some(frontmost_app()).filter(|&pid| is_other_app(pid))
}

/// Asks macOS to bring the app with this process ID to front; `false` if it is gone.
pub fn bring_to_front(pid: i32) -> bool {
    // SAFETY: documented, thread-safe NSRunningApplication methods.
    unsafe {
        NSRunningApplication::runningApplicationWithProcessIdentifier(pid)
            .is_some_and(|app| app.activateWithOptions(NSApplicationActivationOptions::empty()))
    }
}

/// This app is the active one.
pub fn is_active() -> bool {
    // SAFETY: documented, thread-safe NSRunningApplication methods.
    unsafe { NSRunningApplication::currentApplication().isActive() }
}

/// Records the frontmost app, so [`restore_frontmost_app`] can hand focus back.
pub fn remember_frontmost_app() {
    PREVIOUS_APP.store(frontmost_app(), Ordering::Relaxed);
}

/// Re-activates the app recorded by [`remember_frontmost_app`].
pub fn restore_frontmost_app() {
    let pid = PREVIOUS_APP.load(Ordering::Relaxed);
    if is_other_app(pid) {
        bring_to_front(pid);
    }
}

/// Makes this app the active one. Callable from any thread.
pub fn activate_app() {
    // SAFETY: documented, thread-safe NSRunningApplication methods.
    unsafe {
        #[allow(deprecated)]
        NSRunningApplication::currentApplication().activateWithOptions(
            NSApplicationActivationOptions::NSApplicationActivateIgnoringOtherApps,
        );
    }
}

/// Bounces the Dock icon until the app is active. Main thread only.
pub fn request_attention() {
    let Some(mtm) = MainThreadMarker::new() else {
        tracing::error!("request_attention called off the main thread");
        return;
    };
    NSApplication::sharedApplication(mtm)
        .requestUserAttention(NSRequestUserAttentionType::NSCriticalRequest);
}

/// Whether a screen shows the point, given in points from the top left of the
/// primary screen. `true` off the main thread, where screens cannot be read.
pub fn point_visible(x: f32, y: f32) -> bool {
    let Some(mtm) = MainThreadMarker::new() else {
        return true;
    };
    let frames: Vec<_> = NSScreen::screens(mtm).iter().map(NSScreen::frame).collect();
    any_contains(&frames, x.into(), y.into())
}

/// The primary screen without the menu bar and the Dock. `None` off the main
/// thread.
#[allow(clippy::cast_possible_truncation)]
pub fn work_area() -> Option<Area> {
    let screens = NSScreen::screens(MainThreadMarker::new()?);
    let screen = screens.first()?;
    let (full, visible) = (screen.frame(), screen.visibleFrame());
    // AppKit's y axis points up.
    let y = full.size.height - (visible.origin.y + visible.size.height);
    Some(Area {
        x: visible.origin.x as f32,
        y: y as f32,
        width: visible.size.width as f32,
        height: visible.size.height as f32,
    })
}

/// `frames` are in `AppKit` coordinates: y points up from the bottom of the
/// primary screen, which comes first.
fn any_contains(frames: &[NSRect], x: f64, y: f64) -> bool {
    let Some(primary) = frames.first() else {
        return true;
    };
    let y = primary.size.height - y;
    frames.iter().any(|f| {
        (f.origin.x..f.origin.x + f.size.width).contains(&x)
            && (f.origin.y..f.origin.y + f.size.height).contains(&y)
    })
}

#[cfg(test)]
mod tests {
    use objc2_foundation::{NSPoint, NSSize};

    use super::*;

    #[test]
    fn point_is_looked_up_on_every_screen() {
        let frame = |x, y, w, h| NSRect::new(NSPoint::new(x, y), NSSize::new(w, h));
        // A second screen to the right, its top 100 points above the primary's.
        let screens = [
            frame(0.0, 0.0, 1440.0, 900.0),
            frame(1440.0, -80.0, 1920.0, 1080.0),
        ];
        assert!(any_contains(&screens, 10.0, 10.0));
        assert!(any_contains(&screens, 2000.0, -50.0));
        assert!(!any_contains(&screens, 10.0, -50.0), "above the primary");
        assert!(!any_contains(&screens[..1], 2000.0, 10.0), "removed");
        assert!(any_contains(&[], 0.0, 0.0), "unknown screens");
    }
}
