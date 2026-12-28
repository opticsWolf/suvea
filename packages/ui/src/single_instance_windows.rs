//! Windows single-instance guard scoped to the active data folder.
//!
//! Two running copies sharing `%LOCALAPPDATA%\dev.suvea.app\svea_data` would
//! load separate in-memory snapshots and overwrite each other's entries on
//! save. This module takes a named kernel mutex derived from the data folder
//! path (so test runs with separate `LOCALAPPDATA` folders stay isolated). On a
//! second start for the same folder it locates the first instance's main
//! window, restores and focuses it, and returns `None` so the second process
//! exits without opening the store or WebView.

use std::ffi::c_void;
use std::path::Path;
use std::time::Duration;

const ERROR_ALREADY_EXISTS: u32 = 183;
const INVALID_HANDLE_VALUE: isize = -1;
const PAGE_READWRITE: u32 = 0x04;
const FILE_MAP_ALL_ACCESS: u32 = 0x000F_001F;
const FILE_MAP_READ: u32 = 0x0004;
const GW_OWNER: u32 = 4;
const SW_RESTORE: i32 = 9;

#[link(name = "kernel32")]
unsafe extern "system" {
    fn CreateMutexW(
        lp_mutex_attributes: *const c_void,
        b_initial_owner: i32,
        lp_name: *const u16,
    ) -> isize;
    fn GetLastError() -> u32;
    fn CloseHandle(h_object: isize) -> i32;
    fn CreateFileMappingW(
        h_file: isize,
        lp_file_mapping_attributes: *const c_void,
        fl_protect: u32,
        dw_maximum_size_high: u32,
        dw_maximum_size_low: u32,
        lp_name: *const u16,
    ) -> isize;
    fn OpenFileMappingW(
        dw_desired_access: u32,
        b_inherit_handle: i32,
        lp_name: *const u16,
    ) -> isize;
    fn MapViewOfFile(
        h_file_mapping_object: isize,
        dw_desired_access: u32,
        dw_file_offset_high: u32,
        dw_file_offset_low: u32,
        dw_number_of_bytes_to_map: usize,
    ) -> *mut c_void;
    fn UnmapViewOfFile(lp_base_address: *const c_void) -> i32;
}

#[link(name = "user32")]
unsafe extern "system" {
    fn EnumWindows(
        lp_enum_func: unsafe extern "system" fn(isize, isize) -> i32,
        l_param: isize,
    ) -> i32;
    fn GetWindowThreadProcessId(hwnd: isize, lpdw_process_id: *mut u32) -> u32;
    fn IsWindowVisible(hwnd: isize) -> i32;
    fn IsIconic(hwnd: isize) -> i32;
    fn GetWindow(hwnd: isize, u_cmd: u32) -> isize;
    fn GetWindowTextW(hwnd: isize, lp_string: *mut u16, n_max_count: i32) -> i32;
    fn ShowWindow(hwnd: isize, n_cmd_show: i32) -> i32;
    fn SetForegroundWindow(hwnd: isize) -> i32;
}

/// Keeps the single-instance kernel objects alive until the process exits.
pub(crate) struct SingleInstanceGuard {
    mutex: isize,
    mapping: isize,
}

impl Drop for SingleInstanceGuard {
    fn drop(&mut self) {
        // SAFETY: Both handles are owned by this guard and closed once here.
        unsafe {
            if self.mapping != 0 {
                let _ = CloseHandle(self.mapping);
            }
            if self.mutex != 0 {
                let _ = CloseHandle(self.mutex);
            }
        }
    }
}

/// Stable FNV-1a hash of a Windows path, ignoring case, slash style, and
/// trailing separators so equivalent paths map to the same lock name.
pub(crate) fn instance_key(data_dir: &Path) -> String {
    let mut normalized = data_dir.to_string_lossy().replace('/', "\\");
    while normalized.len() > 3 && normalized.ends_with('\\') {
        normalized.pop();
    }
    let lowered = normalized.to_lowercase();
    let mut hash: u64 = 0xcbf2_9ce4_8422_2325;
    for byte in lowered.as_bytes() {
        hash ^= *byte as u64;
        hash = hash.wrapping_mul(0x0100_0000_01b3);
    }
    format!("Local\\dev.suvea.app.{hash:016x}")
}

fn wide_nul(s: &str) -> Vec<u16> {
    s.encode_utf16().chain(std::iter::once(0)).collect()
}

/// Acquire the per-data-folder instance lock. Returns `Some(guard)` for the
/// first instance, or `None` if another instance is already running (after
/// trying to bring that instance's window to the front).
pub(crate) fn acquire(data_dir: &Path) -> Option<SingleInstanceGuard> {
    let base = instance_key(data_dir);
    let mutex_name = wide_nul(&format!("{base}.mutex"));
    let mapping_name = wide_nul(&format!("{base}.pid"));

    // SAFETY: Standard Win32 named mutex and shared-memory creation with
    // NUL-terminated UTF-16 names.
    unsafe {
        let mutex = CreateMutexW(std::ptr::null(), 0, mutex_name.as_ptr());
        if mutex == 0 {
            // Do not block startup if the OS unexpectedly refuses to create
            // the mutex.
            return Some(SingleInstanceGuard {
                mutex: 0,
                mapping: 0,
            });
        }
        if GetLastError() == ERROR_ALREADY_EXISTS {
            let _ = CloseHandle(mutex);
            for _ in 0..10 {
                if let Some(pid) = read_owner_pid(&mapping_name) {
                    focus_instance_window(pid);
                    break;
                }
                std::thread::sleep(Duration::from_millis(50));
            }
            return None;
        }
        let mapping = CreateFileMappingW(
            INVALID_HANDLE_VALUE,
            std::ptr::null(),
            PAGE_READWRITE,
            0,
            std::mem::size_of::<u32>() as u32,
            mapping_name.as_ptr(),
        );
        if mapping != 0 {
            let view = MapViewOfFile(
                mapping,
                FILE_MAP_ALL_ACCESS,
                0,
                0,
                std::mem::size_of::<u32>(),
            );
            if !view.is_null() {
                let pid = std::process::id();
                std::ptr::copy_nonoverlapping(
                    &pid as *const u32 as *const u8,
                    view as *mut u8,
                    std::mem::size_of::<u32>(),
                );
                let _ = UnmapViewOfFile(view);
            }
        }
        Some(SingleInstanceGuard { mutex, mapping })
    }
}

unsafe fn read_owner_pid(mapping_name: &[u16]) -> Option<u32> {
    unsafe {
        let mapping = OpenFileMappingW(FILE_MAP_READ, 0, mapping_name.as_ptr());
        if mapping == 0 {
            return None;
        }
        let view = MapViewOfFile(mapping, FILE_MAP_READ, 0, 0, std::mem::size_of::<u32>());
        let pid = if view.is_null() {
            None
        } else {
            let mut raw = 0u32;
            std::ptr::copy_nonoverlapping(
                view as *const u8,
                &mut raw as *mut u32 as *mut u8,
                std::mem::size_of::<u32>(),
            );
            let _ = UnmapViewOfFile(view);
            (raw != 0).then_some(raw)
        };
        let _ = CloseHandle(mapping);
        pid
    }
}

struct EnumState {
    target_pid: u32,
    found: isize,
}

unsafe extern "system" fn enum_window_proc(hwnd: isize, l_param: isize) -> i32 {
    unsafe {
        let state = &mut *(l_param as *mut EnumState);
        let mut pid = 0u32;
        GetWindowThreadProcessId(hwnd, &mut pid);
        if pid != state.target_pid {
            return 1;
        }
        if IsWindowVisible(hwnd) == 0 || GetWindow(hwnd, GW_OWNER) != 0 {
            return 1;
        }
        let mut buf = [0u16; 64];
        let len = GetWindowTextW(hwnd, buf.as_mut_ptr(), buf.len() as i32);
        if len <= 0 {
            return 1;
        }
        let title = String::from_utf16_lossy(&buf[..len as usize]);
        if title == "Süvea" {
            state.found = hwnd;
            return 0;
        }
        1
    }
}

unsafe fn focus_instance_window(target_pid: u32) {
    unsafe {
        let mut state = EnumState {
            target_pid,
            found: 0,
        };
        let _ = EnumWindows(enum_window_proc, &mut state as *mut EnumState as isize);
        if state.found != 0 {
            if IsIconic(state.found) != 0 {
                let _ = ShowWindow(state.found, SW_RESTORE);
            }
            let _ = SetForegroundWindow(state.found);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn instance_key_normalizes_case_slashes_and_trailing_separator() {
        let a = instance_key(Path::new(r"C:\Users\Test\AppData\Local\dev.suvea.app\svea_data"));
        let b = instance_key(Path::new(r"c:/users/test/appdata/local/dev.suvea.app/svea_data\"));
        let other = instance_key(Path::new(r"C:\Users\Other\AppData\Local\dev.suvea.app\svea_data"));

        assert!(a.starts_with("Local\\dev.suvea.app."), "{a}");
        assert_eq!(a, b);
        assert_ne!(a, other);
    }
}
