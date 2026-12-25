//! Windows process identity (user SID, session), focus hand-back and monitor lookup.
#![allow(unsafe_code)]

use std::io;
use std::ptr;
use std::sync::atomic::{AtomicPtr, Ordering};

use crate::display::Area;
use windows_sys::Win32::Foundation::{CloseHandle, HANDLE, LPARAM, LocalFree, POINT, RECT};
use windows_sys::Win32::Graphics::Gdi::{
    EnumDisplayMonitors, GetMonitorInfoW, HDC, HMONITOR, MONITOR_DEFAULTTONULL,
    MONITOR_DEFAULTTOPRIMARY, MONITORINFO, MonitorFromPoint,
};
use windows_sys::Win32::Security::Authorization::ConvertSidToStringSidW;
use windows_sys::Win32::Security::{GetTokenInformation, TOKEN_QUERY, TOKEN_USER, TokenUser};
use windows_sys::Win32::System::RemoteDesktop::ProcessIdToSessionId;
use windows_sys::Win32::System::Threading::{
    GetCurrentProcess, OpenProcess, OpenProcessToken, PROCESS_QUERY_LIMITED_INFORMATION,
};
use windows_sys::Win32::UI::HiDpi::{GetDpiForMonitor, MDT_EFFECTIVE_DPI};
use windows_sys::Win32::UI::WindowsAndMessaging::{
    GetForegroundWindow, GetWindowThreadProcessId, SetForegroundWindow, USER_DEFAULT_SCREEN_DPI,
};
use windows_sys::core::BOOL;

/// Closes a handle on drop.
struct Handle(HANDLE);

impl Drop for Handle {
    fn drop(&mut self) {
        // SAFETY: the handle was opened by us and is closed once.
        unsafe { CloseHandle(self.0) };
    }
}

/// String SID (`S-1-5-21-…`) of the user that process `pid` runs as;
/// `None` means this process.
pub fn process_user_sid(pid: Option<u32>) -> io::Result<String> {
    let opened;
    let process = match pid {
        // Pseudo handle: needs no closing.
        // SAFETY: no preconditions.
        None => unsafe { GetCurrentProcess() },
        Some(pid) => {
            // SAFETY: plain call; a null result is checked below.
            let h = unsafe { OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, 0, pid) };
            if h.is_null() {
                return Err(io::Error::last_os_error());
            }
            opened = Handle(h);
            opened.0
        }
    };
    let mut token = ptr::null_mut();
    // SAFETY: `process` is a valid process handle; `token` is a valid out pointer.
    if unsafe { OpenProcessToken(process, TOKEN_QUERY, &raw mut token) } == 0 {
        return Err(io::Error::last_os_error());
    }
    let token = Handle(token);

    let mut len = 0u32;
    // Size query; fails with ERROR_INSUFFICIENT_BUFFER and sets `len`.
    // SAFETY: a null buffer with length 0 is allowed for the size query.
    unsafe { GetTokenInformation(token.0, TokenUser, ptr::null_mut(), 0, &raw mut len) };
    // u64 elements keep the buffer aligned for TOKEN_USER.
    let mut buf = vec![0u64; (len as usize).div_ceil(8)];
    // SAFETY: `buf` holds at least `len` writable bytes.
    if unsafe {
        GetTokenInformation(
            token.0,
            TokenUser,
            buf.as_mut_ptr().cast(),
            len,
            &raw mut len,
        )
    } == 0
    {
        return Err(io::Error::last_os_error());
    }
    // SAFETY: the call succeeded, so `buf` starts with an initialized TOKEN_USER.
    let user = unsafe { &*buf.as_ptr().cast::<TOKEN_USER>() };

    let mut text = ptr::null_mut();
    // SAFETY: `user.User.Sid` points into `buf`, which is alive; `text` is a valid out pointer.
    if unsafe { ConvertSidToStringSidW(user.User.Sid, &raw mut text) } == 0 {
        return Err(io::Error::last_os_error());
    }
    // SAFETY: on success `text` is a NUL-terminated UTF-16 string we must LocalFree.
    let sid = unsafe {
        let mut len = 0;
        while *text.add(len) != 0 {
            len += 1;
        }
        let sid = String::from_utf16_lossy(std::slice::from_raw_parts(text, len));
        LocalFree(text.cast());
        sid
    };
    Ok(sid)
}

/// Terminal Services session that process `pid` runs in.
pub fn process_session_id(pid: u32) -> io::Result<u32> {
    let mut session = 0;
    // SAFETY: `session` is a valid out pointer.
    if unsafe { ProcessIdToSessionId(pid, &raw mut session) } == 0 {
        return Err(io::Error::last_os_error());
    }
    Ok(session)
}

/// Window that had the focus before ours opened; null if none.
static PREVIOUS_WINDOW: AtomicPtr<core::ffi::c_void> = AtomicPtr::new(ptr::null_mut());

/// Records the foreground window unless it is ours, so [`restore_frontmost_app`] can hand focus back.
pub fn remember_frontmost_app() {
    // SAFETY: no preconditions; null when no window has the focus.
    let mut window = unsafe { GetForegroundWindow() };
    let mut pid = 0;
    // SAFETY: `pid` is a valid out pointer; a null or stale window leaves it 0.
    unsafe { GetWindowThreadProcessId(window, &raw mut pid) };
    if pid == std::process::id() {
        window = ptr::null_mut();
    }
    PREVIOUS_WINDOW.store(window, Ordering::Relaxed);
}

/// Focuses the window recorded by [`remember_frontmost_app`].
pub fn restore_frontmost_app() {
    let window = PREVIOUS_WINDOW.load(Ordering::Relaxed);
    // SAFETY: a window handle is only looked up; a stale one makes the call fail.
    if !window.is_null() && unsafe { SetForegroundWindow(window) } == 0 {
        tracing::debug!("Windows refused to give the focus back");
    }
}

fn primary_monitor() -> HMONITOR {
    // SAFETY: no preconditions; the primary monitor always exists.
    unsafe { MonitorFromPoint(POINT { x: 0, y: 0 }, MONITOR_DEFAULTTOPRIMARY) }
}

#[allow(clippy::cast_precision_loss)]
fn monitor_scale(monitor: HMONITOR) -> f32 {
    let (mut dpi, mut dpi_y) = (USER_DEFAULT_SCREEN_DPI, 0);
    // SAFETY: `dpi` and `dpi_y` are valid out pointers, unchanged on failure.
    unsafe { GetDpiForMonitor(monitor, MDT_EFFECTIVE_DPI, &raw mut dpi, &raw mut dpi_y) };
    dpi as f32 / USER_DEFAULT_SCREEN_DPI as f32
}

/// Current scale of the primary monitor. (`GetDpiForSystem` would miss changes
/// since the process started.)
fn primary_scale() -> f32 {
    monitor_scale(primary_monitor())
}

/// Scales of all monitors.
pub fn monitor_scales() -> Vec<f32> {
    unsafe extern "system" fn add(monitor: HMONITOR, _: HDC, _: *mut RECT, scales: LPARAM) -> BOOL {
        // SAFETY: `scales` is the vector passed below, borrowed by nobody else.
        unsafe { &mut *(scales as *mut Vec<f32>) }.push(monitor_scale(monitor));
        1
    }
    let mut scales: Vec<f32> = Vec::new();
    // SAFETY: `add` runs only during the call, while `scales` is alive.
    unsafe {
        EnumDisplayMonitors(
            ptr::null_mut(),
            ptr::null(),
            Some(add),
            (&raw mut scales) as LPARAM,
        );
    }
    scales
}

/// The primary monitor without the taskbar.
#[allow(clippy::cast_possible_truncation, clippy::cast_precision_loss)]
pub fn work_area() -> Option<Area> {
    let mut info = MONITORINFO {
        cbSize: size_of::<MONITORINFO>() as u32,
        ..Default::default()
    };
    // SAFETY: `info` is a valid out pointer with its size set.
    if unsafe { GetMonitorInfoW(primary_monitor(), &raw mut info) } == 0 {
        return None;
    }
    let (area, scale) = (info.rcWork, primary_scale());
    Some(Area {
        x: area.left as f32 / scale,
        y: area.top as f32 / scale,
        width: (area.right - area.left) as f32 / scale,
        height: (area.bottom - area.top) as f32 / scale,
    })
}

/// Always known: new windows start on the primary monitor, except when launched
/// from another one.
#[allow(clippy::unnecessary_wraps)]
pub fn new_window_scale() -> Option<f32> {
    Some(primary_scale())
}

/// Whether a monitor shows the point, given in physical pixels.
#[allow(clippy::cast_possible_truncation)]
pub fn point_visible(x: f32, y: f32) -> bool {
    let point = POINT {
        x: x as i32,
        y: y as i32,
    };
    // SAFETY: no preconditions; null when no monitor contains the point.
    !unsafe { MonitorFromPoint(point, MONITOR_DEFAULTTONULL) }.is_null()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn own_sid_by_pid_matches_current_process() {
        let me = process_user_sid(None).unwrap();
        assert!(me.starts_with("S-1-"), "{me}");
        assert_eq!(process_user_sid(Some(std::process::id())).unwrap(), me);
    }

    #[test]
    fn far_away_point_is_on_no_monitor() {
        assert!(!point_visible(-1.0e6, -1.0e6));
    }

    #[test]
    fn monitors_have_scales() {
        let scales = monitor_scales();
        assert!(scales.contains(&primary_scale()), "{scales:?}");
    }

    #[test]
    fn work_area_is_not_empty() {
        let area = work_area().unwrap();
        assert!(area.width > 0.0 && area.height > 0.0, "{area:?}");
    }

    #[test]
    fn session_of_current_process() {
        assert!(process_session_id(std::process::id()).is_ok());
    }
}
