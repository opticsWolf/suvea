//! Windows OS session lock (`Win+L`) and sleep/suspend detection.
//!
//! Creates a hidden top-level normal window (NOT `HWND_MESSAGE`, because
//! message-only windows do not receive system broadcasts such as
//! `WM_POWERBROADCAST`) on a dedicated thread, and subscribes to both
//! `WTSRegisterSessionNotification` (`WM_WTSSESSION_CHANGE` / `WTS_SESSION_LOCK`)
//! and `RegisterSuspendResumeNotification` (`WM_POWERBROADCAST` /
//! `PBT_APMSUSPEND`, covering both legacy S3 sleep broadcasts and Modern
//! Standby / S0ix). Dropping [`OsLockWatcher`] posts `WM_CLOSE` to tear down
//! the window and thread cleanly.

use std::ffi::c_void;
use std::sync::atomic::{AtomicIsize, Ordering};
use std::sync::Arc;

use tokio::sync::mpsc::{self, UnboundedReceiver, UnboundedSender};

const WS_EX_TOOLWINDOW: u32 = 0x0000_0080;
const WS_EX_NOACTIVATE: u32 = 0x0800_0000;
const WM_DESTROY: u32 = 0x0002;
const WM_CLOSE: u32 = 0x0010;
const WM_POWERBROADCAST: u32 = 0x0218;
const WM_WTSSESSION_CHANGE: u32 = 0x02B1;
const PBT_APMSUSPEND: usize = 0x0004;
const WTS_SESSION_LOCK: usize = 0x7;
const NOTIFY_FOR_THIS_SESSION: u32 = 0;
const DEVICE_NOTIFY_WINDOW_HANDLE: u32 = 0;
const GWLP_USERDATA: i32 = -21;

#[repr(C)]
struct WndClassExW {
    cb_size: u32,
    style: u32,
    lpfn_wnd_proc: Option<unsafe extern "system" fn(isize, u32, usize, isize) -> isize>,
    cb_cls_extra: i32,
    cb_wnd_extra: i32,
    h_instance: isize,
    h_icon: isize,
    h_cursor: isize,
    hbr_background: isize,
    lpsz_menu_name: *const u16,
    lpsz_class_name: *const u16,
    h_icon_sm: isize,
}

#[repr(C)]
struct Msg {
    hwnd: isize,
    message: u32,
    w_param: usize,
    l_param: isize,
    time: u32,
    pt_x: i32,
    pt_y: i32,
}

#[link(name = "user32")]
unsafe extern "system" {
    fn RegisterClassExW(lpwcx: *const WndClassExW) -> u16;
    fn CreateWindowExW(
        dw_ex_style: u32,
        lp_class_name: *const u16,
        lp_window_name: *const u16,
        dw_style: u32,
        x: i32,
        y: i32,
        n_width: i32,
        n_height: i32,
        h_wnd_parent: isize,
        h_menu: isize,
        h_instance: isize,
        lp_param: *mut c_void,
    ) -> isize;
    fn DestroyWindow(hwnd: isize) -> i32;
    fn DefWindowProcW(hwnd: isize, msg: u32, w_param: usize, l_param: isize) -> isize;
    fn GetMessageW(
        lp_msg: *mut Msg,
        hwnd: isize,
        w_msg_filter_min: u32,
        w_msg_filter_max: u32,
    ) -> i32;
    fn TranslateMessage(lp_msg: *const Msg) -> i32;
    fn DispatchMessageW(lp_msg: *const Msg) -> isize;
    fn PostMessageW(hwnd: isize, msg: u32, w_param: usize, l_param: isize) -> i32;
    fn PostQuitMessage(n_exit_code: i32);
    fn SetWindowLongPtrW(hwnd: isize, n_index: i32, dw_new_long: isize) -> isize;
    fn GetWindowLongPtrW(hwnd: isize, n_index: i32) -> isize;
    fn RegisterSuspendResumeNotification(h_recipient: isize, flags: u32) -> isize;
    fn UnregisterSuspendResumeNotification(registration_handle: isize) -> i32;
}

#[link(name = "kernel32")]
unsafe extern "system" {
    fn GetModuleHandleW(lp_module_name: *const u16) -> isize;
}

#[link(name = "wtsapi32")]
unsafe extern "system" {
    fn WTSRegisterSessionNotification(hwnd: isize, dw_flags: u32) -> i32;
    fn WTSUnRegisterSessionNotification(hwnd: isize) -> i32;
}

struct WindowState {
    tx: UnboundedSender<()>,
    power_notify: isize,
}

/// Decides whether a Win32 message represents an OS session lock or sleep event.
pub(crate) fn is_lock_or_sleep_message(msg: u32, w_param: usize) -> bool {
    (msg == WM_WTSSESSION_CHANGE && w_param == WTS_SESSION_LOCK)
        || (msg == WM_POWERBROADCAST && w_param == PBT_APMSUSPEND)
}

unsafe extern "system" fn wnd_proc(
    hwnd: isize,
    msg: u32,
    w_param: usize,
    l_param: isize,
) -> isize {
    unsafe {
        if is_lock_or_sleep_message(msg, w_param) {
            let ptr = GetWindowLongPtrW(hwnd, GWLP_USERDATA) as *const WindowState;
            if !ptr.is_null() {
                let _ = (&*ptr).tx.send(());
            }
            return 0;
        }
        match msg {
            WM_CLOSE => {
                let _ = DestroyWindow(hwnd);
                0
            }
            WM_DESTROY => {
                let _ = WTSUnRegisterSessionNotification(hwnd);
                let ptr = SetWindowLongPtrW(hwnd, GWLP_USERDATA, 0) as *mut WindowState;
                if !ptr.is_null() {
                    let state = Box::from_raw(ptr);
                    if state.power_notify != 0 {
                        let _ = UnregisterSuspendResumeNotification(state.power_notify);
                    }
                }
                PostQuitMessage(0);
                0
            }
            _ => DefWindowProcW(hwnd, msg, w_param, l_param),
        }
    }
}

/// Active handle to the Windows session-lock / sleep watcher thread.
pub(crate) struct OsLockWatcher {
    hwnd: Arc<AtomicIsize>,
}

impl Drop for OsLockWatcher {
    fn drop(&mut self) {
        let hwnd = self.hwnd.swap(0, Ordering::SeqCst);
        if hwnd != 0 {
            // SAFETY: `hwnd` is the hidden top-level window owned by the
            // watcher thread; `PostMessageW` is thread-safe.
            unsafe {
                PostMessageW(hwnd, WM_CLOSE, 0, 0);
            }
        }
    }
}

/// Spawn the Windows session-lock and sleep listener. Returns a handle (which
/// shuts the listener down on drop) and a receiver that fires on `Win+L` or
/// system suspend/sleep.
pub(crate) fn spawn() -> (OsLockWatcher, UnboundedReceiver<()>) {
    let (tx, rx) = mpsc::unbounded_channel();
    let hwnd_slot = Arc::new(AtomicIsize::new(0));
    let hwnd_thread = hwnd_slot.clone();

    let _ = std::thread::Builder::new()
        .name("suvea-os-lock".into())
        .spawn(move || {
            let class_name: Vec<u16> = "SuveaSessionLockWatcher\0".encode_utf16().collect();
            let window_name: Vec<u16> = "SuveaLock\0".encode_utf16().collect();
            // SAFETY: Hidden top-level window setup and message pump live
            // entirely on this thread; `state_ptr` is freed in `WM_DESTROY`.
            unsafe {
                let h_instance = GetModuleHandleW(std::ptr::null());
                let wc = WndClassExW {
                    cb_size: std::mem::size_of::<WndClassExW>() as u32,
                    style: 0,
                    lpfn_wnd_proc: Some(wnd_proc),
                    cb_cls_extra: 0,
                    cb_wnd_extra: 0,
                    h_instance,
                    h_icon: 0,
                    h_cursor: 0,
                    hbr_background: 0,
                    lpsz_menu_name: std::ptr::null(),
                    lpsz_class_name: class_name.as_ptr(),
                    h_icon_sm: 0,
                };
                let _ = RegisterClassExW(&wc);
                // Top-level hidden window (`h_wnd_parent = 0`, no `WS_VISIBLE`,
                // tool-window + no-activate) so it receives `WM_POWERBROADCAST`
                // broadcasts while never appearing in taskbar or Alt+Tab.
                let hwnd = CreateWindowExW(
                    WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE,
                    class_name.as_ptr(),
                    window_name.as_ptr(),
                    0,
                    0,
                    0,
                    0,
                    0,
                    0,
                    0,
                    h_instance,
                    std::ptr::null_mut(),
                );
                if hwnd == 0 {
                    return;
                }
                let power_notify =
                    RegisterSuspendResumeNotification(hwnd, DEVICE_NOTIFY_WINDOW_HANDLE);
                let state_ptr = Box::into_raw(Box::new(WindowState { tx, power_notify }));
                SetWindowLongPtrW(hwnd, GWLP_USERDATA, state_ptr as isize);
                let _ = WTSRegisterSessionNotification(hwnd, NOTIFY_FOR_THIS_SESSION);
                hwnd_thread.store(hwnd, Ordering::SeqCst);

                let mut msg: Msg = std::mem::zeroed();
                while GetMessageW(&mut msg, 0, 0, 0) > 0 {
                    TranslateMessage(&msg);
                    DispatchMessageW(&msg);
                }
                hwnd_thread.store(0, Ordering::SeqCst);
            }
        });

    (OsLockWatcher { hwnd: hwnd_slot }, rx)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn recognizes_windows_session_lock_and_suspend_messages() {
        assert!(is_lock_or_sleep_message(WM_WTSSESSION_CHANGE, WTS_SESSION_LOCK));
        assert!(is_lock_or_sleep_message(WM_POWERBROADCAST, PBT_APMSUSPEND));
        // Session unlock (0x8) and resume (0x7) must not trigger a lock.
        assert!(!is_lock_or_sleep_message(WM_WTSSESSION_CHANGE, 0x8));
        assert!(!is_lock_or_sleep_message(WM_POWERBROADCAST, 0x0007));
    }

    #[tokio::test]
    async fn hidden_top_level_window_receives_sleep_and_session_lock_messages() {
        #[link(name = "user32")]
        unsafe extern "system" {
            fn GetParent(hwnd: isize) -> isize;
            fn IsWindowVisible(hwnd: isize) -> i32;
        }

        let (watcher, mut rx) = spawn();
        let mut hwnd = 0isize;
        for _ in 0..100 {
            hwnd = watcher.hwnd.load(Ordering::SeqCst);
            if hwnd != 0 {
                break;
            }
            tokio::time::sleep(std::time::Duration::from_millis(10)).await;
        }
        assert_ne!(hwnd, 0, "watcher window failed to initialize");
        // Verify it is a hidden top-level window (NOT a message-only child).
        unsafe {
            assert_eq!(GetParent(hwnd), 0, "must be a top-level window for broadcasts");
            assert_eq!(IsWindowVisible(hwnd), 0, "watcher window must remain hidden");
            assert_ne!(PostMessageW(hwnd, WM_POWERBROADCAST, PBT_APMSUSPEND, 0), 0);
            assert_ne!(PostMessageW(hwnd, WM_WTSSESSION_CHANGE, WTS_SESSION_LOCK, 0), 0);
        }

        tokio::time::timeout(std::time::Duration::from_secs(2), rx.recv())
            .await
            .expect("did not receive WM_POWERBROADCAST in time")
            .expect("channel closed before sleep event");
        tokio::time::timeout(std::time::Duration::from_secs(2), rx.recv())
            .await
            .expect("did not receive WM_WTSSESSION_CHANGE in time")
            .expect("channel closed before session-lock event");

        drop(watcher);
    }
}
