//! Dioxus entry point.
//!
//! Desktop renders in a WebView (via `wry`/`tao`); mobile reuses the same RSX
//! drawn into a native view. Platform I/O (share, notify, lock) is delegated to
//! `menstrual_core` shim traits once a backend is wired.

use dioxus::desktop::Config;
use dioxus::prelude::*;
use tracing_subscriber::EnvFilter;

mod app;
mod calendar;
mod demo;
mod device;
#[allow(dead_code)]
mod clipboard;
mod focus;
#[cfg(target_os = "android")]
mod biometric_android;
#[cfg(target_os = "ios")]
mod biometric_ios;
#[cfg(target_os = "android")]
mod clipboard_android;
#[cfg(target_os = "android")]
mod data_dir_android;
#[cfg(target_os = "ios")]
mod data_dir_ios;
#[cfg(target_os = "android")]
mod device_key_android;
#[cfg(target_os = "ios")]
mod device_key_ios;
#[cfg(target_os = "android")]
mod export_android;
mod file_pick;
#[cfg(target_os = "ios")]
mod clipboard_ios;
#[cfg(target_os = "android")]
mod system_bars_android;
#[cfg(target_os = "ios")]
mod system_bars_ios;
mod hyphen;
mod i18n;
mod lock;
mod notify;
#[cfg(target_os = "android")]
mod notify_android;
#[cfg(target_os = "ios")]
mod notify_ios;
#[cfg(target_os = "ios")]
mod qr_scan_ios;
#[cfg(target_os = "ios")]
mod share_ios;
#[cfg(target_os = "windows")]
mod os_lock_windows;
#[cfg(target_os = "windows")]
mod single_instance_windows;
#[cfg(target_os = "windows")]
mod titlebar_windows;
mod prefs;
mod qr;
mod qr_scan;
mod report;
mod report_pdf;
mod send;
mod share;
mod store;
mod sync;
mod theme;
mod ui;
mod views;

fn main() {
    init_tracing();
    tracing::info!("Süvea starting");
    #[cfg(target_os = "windows")]
    let _instance_guard = match store::windows_data_dir() {
        Some(dir) => match single_instance_windows::acquire(&dir) {
            Some(guard) => Some(guard),
            None => {
                tracing::info!(
                    dir = %dir.display(),
                    "another Süvea instance is already running for this data folder; exiting"
                );
                return;
            }
        },
        None => None,
    };
    // The WebView sits behind the page; give it the default (Aurora) theme's
    // background so no white frame or flash shows before the first paint or
    // at the window edges.
    // The Dioxus shell HTML ships without a charset declaration, so umlauts
    // and symbols depend on WebView sniffing — declare UTF-8 explicitly.
    // The second line repeats Dioxus' own, plus `viewport-fit=cover`: on iOS
    // the page then runs on behind the clock and the bottom edge.
    let config = Config::new()
        .with_background_color((245, 241, 255, 255))
        .with_custom_head(
            r#"<meta charset="utf-8">
<meta name="viewport" content="width=device-width, initial-scale=1.0, maximum-scale=1.0, user-scalable=no, viewport-fit=cover">"#
                .to_string(),
        )
        .with_window(window());
    // Hide Dioxus' default English menu bar on Windows and Linux. Keep it on
    // macOS, where copy/paste/select-all shortcuts depend on the app menu.
    #[cfg(any(target_os = "windows", target_os = "linux"))]
    let config = config.with_menu(None);
    #[cfg(target_os = "windows")]
    let config = match store::windows_webview_dir() {
        Some(dir) => config.with_data_directory(dir),
        None => config,
    };
    #[cfg(target_os = "android")]
    let config = config.with_custom_event_handler(end_at_once);
    LaunchBuilder::new().with_cfg(config).launch(app::App);
}

/// End the process as soon as the app is closed on Android.
///
/// Going back on the first page closes the window and ends the event loop, and
/// `tao` then calls `exit()`. That tears down the C++ libraries while Android's
/// render thread still frees its buffers with them, which now and then aborts
/// ("pthread_mutex_lock called on a destroyed mutex", seen on a Motorola Edge
/// 40). `_exit` skips the teardown. Nothing is lost: entries are written when
/// they are made.
#[cfg(target_os = "android")]
fn end_at_once<T>(
    event: &dioxus::desktop::tao::event::Event<'_, T>,
    _: &dioxus::desktop::tao::event_loop::EventLoopWindowTarget<T>,
) {
    if matches!(event, dioxus::desktop::tao::event::Event::LoopDestroyed) {
        // SAFETY: `_exit` takes no pointers and does not return.
        unsafe { libc::_exit(0) }
    }
}

#[cfg(not(any(target_os = "android", target_os = "ios")))]
const DEFAULT_WINDOW_WIDTH: f64 = 1200.0;
#[cfg(not(any(target_os = "android", target_os = "ios")))]
const DEFAULT_WINDOW_HEIGHT: f64 = 800.0;
#[cfg(not(any(target_os = "android", target_os = "ios")))]
const MIN_WINDOW_WIDTH: f64 = 360.0;
#[cfg(not(any(target_os = "android", target_os = "ios")))]
const MIN_WINDOW_HEIGHT: f64 = 560.0;

#[cfg(any(target_os = "windows", test))]
#[derive(Debug, Clone, Copy, PartialEq)]
struct WindowGeometry {
    inner_width: f64,
    inner_height: f64,
    pos_x: f64,
    pos_y: f64,
}

/// Compute a logical inner size and outer top-left position that aims for
/// 1200 × 800 centered in the monitor's usable work area (without the taskbar),
/// shrinking to fit smaller or scaled screens.
#[cfg(any(target_os = "windows", test))]
fn compute_window_geometry(
    work_x: f64,
    work_y: f64,
    work_w: f64,
    work_h: f64,
    frame_w: f64,
    frame_h: f64,
) -> WindowGeometry {
    let target_w = 1200.0_f64;
    let target_h = 800.0_f64;
    let min_w = 360.0_f64;
    let min_h = 560.0_f64;
    let max_inner_w = (work_w - frame_w).max(min_w);
    let max_inner_h = (work_h - frame_h).max(min_h);
    let inner_width = target_w.min(max_inner_w).round();
    let inner_height = target_h.min(max_inner_h).round();
    let outer_w = inner_width + frame_w;
    let outer_h = inner_height + frame_h;
    let pos_x = (work_x + ((work_w - outer_w) / 2.0).max(0.0)).round();
    let pos_y = (work_y + ((work_h - outer_h) / 2.0).max(0.0)).round();
    WindowGeometry {
        inner_width,
        inner_height,
        pos_x,
        pos_y,
    }
}

/// Query the primary monitor's usable work area (excluding the taskbar) and
/// standard overlapped-window frame overhead in logical pixels.
#[cfg(target_os = "windows")]
fn primary_work_area_and_frame_logical() -> Option<(f64, f64, f64, f64, f64, f64)> {
    const MONITOR_DEFAULTTOPRIMARY: u32 = 1;
    const MDT_EFFECTIVE_DPI: i32 = 0;
    const WS_OVERLAPPEDWINDOW: u32 = 0x00CF_0000;
    const DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2: isize = -4;

    #[repr(C)]
    #[derive(Clone, Copy)]
    struct Point {
        x: i32,
        y: i32,
    }
    #[repr(C)]
    #[derive(Clone, Copy)]
    struct Rect {
        left: i32,
        top: i32,
        right: i32,
        bottom: i32,
    }
    #[repr(C)]
    struct MonitorInfo {
        cb_size: u32,
        rc_monitor: Rect,
        rc_work: Rect,
        dw_flags: u32,
    }

    #[link(name = "user32")]
    unsafe extern "system" {
        fn MonitorFromPoint(pt: Point, dw_flags: u32) -> isize;
        fn GetMonitorInfoW(h_monitor: isize, lpmi: *mut MonitorInfo) -> i32;
        fn SetThreadDpiAwarenessContext(dpi_context: isize) -> isize;
        fn AdjustWindowRectExForDpi(
            lp_rect: *mut Rect,
            dw_style: u32,
            b_menu: i32,
            dw_ex_style: u32,
            dpi: u32,
        ) -> i32;
    }
    #[link(name = "shcore")]
    unsafe extern "system" {
        fn GetDpiForMonitor(
            h_monitor: isize,
            dpi_type: i32,
            dpi_x: *mut u32,
            dpi_y: *mut u32,
        ) -> i32;
    }

    struct DpiContextGuard(isize);
    impl Drop for DpiContextGuard {
        fn drop(&mut self) {
            if self.0 != 0 {
                // SAFETY: Restores the thread's previous DPI awareness context.
                unsafe {
                    let _ = SetThreadDpiAwarenessContext(self.0);
                }
            }
        }
    }

    // SAFETY: Standard Win32 monitor/DPI queries using initialized structs.
    unsafe {
        let prev = SetThreadDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2);
        let _guard = DpiContextGuard(prev);
        let hmon = MonitorFromPoint(Point { x: 0, y: 0 }, MONITOR_DEFAULTTOPRIMARY);
        if hmon == 0 {
            return None;
        }
        let mut info = MonitorInfo {
            cb_size: std::mem::size_of::<MonitorInfo>() as u32,
            rc_monitor: Rect {
                left: 0,
                top: 0,
                right: 0,
                bottom: 0,
            },
            rc_work: Rect {
                left: 0,
                top: 0,
                right: 0,
                bottom: 0,
            },
            dw_flags: 0,
        };
        if GetMonitorInfoW(hmon, &mut info) == 0 {
            return None;
        }
        let mut dpi_x: u32 = 96;
        let mut dpi_y: u32 = 96;
        if GetDpiForMonitor(hmon, MDT_EFFECTIVE_DPI, &mut dpi_x, &mut dpi_y) != 0 || dpi_x == 0 {
            dpi_x = 96;
        }
        let scale = dpi_x as f64 / 96.0;
        let mut frame = Rect {
            left: 0,
            top: 0,
            right: 0,
            bottom: 0,
        };
        let (frame_w, frame_h) = if AdjustWindowRectExForDpi(
            &mut frame,
            WS_OVERLAPPEDWINDOW,
            0,
            0,
            dpi_x,
        ) != 0
        {
            (
                (frame.right - frame.left) as f64 / scale,
                (frame.bottom - frame.top) as f64 / scale,
            )
        } else {
            (16.0, 39.0)
        };
        let work_x = info.rc_work.left as f64 / scale;
        let work_y = info.rc_work.top as f64 / scale;
        let work_w = (info.rc_work.right - info.rc_work.left) as f64 / scale;
        let work_h = (info.rc_work.bottom - info.rc_work.top) as f64 / scale;
        Some((work_x, work_y, work_w, work_h, frame_w, frame_h))
    }
}

/// The app window with title, desktop size/position, and icon (Windows and
/// Linux; elsewhere the system takes the icon from the app itself). Phones
/// keep their default fullscreen window untouched.
fn window() -> dioxus::desktop::tao::window::WindowBuilder {
    let window = dioxus::desktop::tao::window::WindowBuilder::new().with_title("Süvea");
    // Phones stay upright, tablets may turn. Android: MainActivity.kt.
    #[cfg(target_os = "ios")]
    let window = {
        use dioxus::desktop::tao::platform::ios::{ValidOrientations, WindowBuilderExtIOS};
        let phone = objc2::MainThreadMarker::new().is_some_and(qr_scan_ios::is_phone);
        window.with_valid_orientations(if phone {
            ValidOrientations::Portrait
        } else {
            ValidOrientations::LandscapeAndPortrait
        })
    };
    #[cfg(not(any(target_os = "android", target_os = "ios")))]
    let window = {
        use dioxus::desktop::tao::dpi::LogicalSize;
        window.with_min_inner_size(LogicalSize::new(MIN_WINDOW_WIDTH, MIN_WINDOW_HEIGHT))
    };
    #[cfg(target_os = "windows")]
    let window = {
        use dioxus::desktop::tao::dpi::{LogicalPosition, LogicalSize, PhysicalSize};
        use dioxus::desktop::tao::platform::windows::{IconExtWindows, WindowBuilderExtWindows};
        use dioxus::desktop::tao::window::Icon;
        // 32512: the icon inside the program file, see build.rs and Dioxus.toml.
        let icon = |px| Icon::from_resource(32512, Some(PhysicalSize::new(px, px))).ok();
        // Start hidden until titlebar_windows installs the frameless subclass
        // and the WebView paints its first frame (no native-frame or white flash).
        let window = window
            .with_visible(false)
            .with_window_icon(icon(32))
            .with_taskbar_icon(icon(64));
        match primary_work_area_and_frame_logical() {
            Some((wx, wy, ww, wh, _fw, _fh)) => {
                // Custom title bar has zero native frame overhead: 1200 x 800 total.
                let g = compute_window_geometry(wx, wy, ww, wh, 0.0, 0.0);
                window
                    .with_inner_size(LogicalSize::new(g.inner_width, g.inner_height))
                    .with_position(LogicalPosition::new(g.pos_x, g.pos_y))
            }
            None => window.with_inner_size(LogicalSize::new(
                DEFAULT_WINDOW_WIDTH,
                DEFAULT_WINDOW_HEIGHT,
            )),
        }
    };
    #[cfg(any(target_os = "macos", target_os = "linux"))]
    let window = {
        use dioxus::desktop::tao::dpi::LogicalSize;
        window.with_inner_size(LogicalSize::new(
            DEFAULT_WINDOW_WIDTH,
            DEFAULT_WINDOW_HEIGHT,
        ))
    };
    #[cfg(target_os = "linux")]
    let window = window.with_window_icon(
        dioxus::desktop::icon_from_memory(include_bytes!("../icons/suvea-256.png")).ok(),
    );
    window
}

/// Configure structured logging for the app.
///
/// The level comes from `RUST_LOG` (e.g. `RUST_LOG=debug`). Absent that, the
/// P2P/sync crates (`iroh`, `iroh_relay`, `noq_proto`, `pkarr`, `hickory_*`)
/// are silenced to `WARN` so their debug traffic doesn't bury the app's own
/// `info`/`debug` logs; everything else stays at `info`.
fn init_tracing() {
    let filter = EnvFilter::try_from_default_env().unwrap_or_else(|_| {
        EnvFilter::new(
            "info,\
             iroh=warn,\
             iroh_relay=warn,\
             iroh_relay_client=warn,\
             noq_proto=warn,\
             pkarr=warn,\
             hickory_resolver=warn,\
             hickory_net=warn",
        )
    });
    tracing_subscriber::fmt()
        .with_env_filter(filter)
        .with_target(true)
        .init();
}

#[cfg(test)]
mod tests {
    use super::compute_window_geometry;

    #[test]
    fn desktop_window_opens_1200x800_centered_when_screen_is_large_enough() {
        // 1920x1080 at 100% with a 48 px taskbar.
        let g = compute_window_geometry(0.0, 0.0, 1920.0, 1032.0, 16.0, 39.0);
        assert_eq!(g.inner_width, 1200.0);
        assert_eq!(g.inner_height, 800.0);
        assert_eq!(g.pos_x, 352.0);
        assert_eq!(g.pos_y, 97.0);
    }

    #[test]
    fn desktop_window_shrinks_to_fit_1366x768_and_1080p_at_150_percent() {
        // 1366x768 at 100% with a 40 px taskbar.
        let laptop = compute_window_geometry(0.0, 0.0, 1366.0, 728.0, 16.0, 39.0);
        assert_eq!(laptop.inner_width, 1200.0);
        assert_eq!(laptop.inner_height, 689.0);
        assert!(laptop.inner_height + 39.0 <= 728.0);
        assert_eq!(laptop.pos_x, 75.0);
        assert_eq!(laptop.pos_y, 0.0);

        // 1920x1080 at 150% => 1280x720 logical, minus 48 logical px taskbar => 1280x672.
        let scaled = compute_window_geometry(0.0, 0.0, 1280.0, 672.0, 16.0, 39.0);
        assert_eq!(scaled.inner_width, 1200.0);
        assert_eq!(scaled.inner_height, 633.0);
        assert!(scaled.inner_width + 16.0 <= 1280.0);
        assert!(scaled.inner_height + 39.0 <= 672.0);
        assert_eq!(scaled.pos_x, 32.0);
        assert_eq!(scaled.pos_y, 0.0);
    }

    #[test]
    fn desktop_window_respects_work_area_offset_and_min_size() {
        // Taskbar on the left (64 px) and top (32 px).
        let g = compute_window_geometry(64.0, 32.0, 1000.0, 700.0, 16.0, 39.0);
        assert_eq!(g.inner_width, 984.0);
        assert_eq!(g.inner_height, 661.0);
        assert_eq!(g.pos_x, 64.0);
        assert_eq!(g.pos_y, 32.0);

        // Extremely narrow/short screen clamps to the minimum size.
        let tiny = compute_window_geometry(0.0, 0.0, 300.0, 400.0, 16.0, 39.0);
        assert_eq!(tiny.inner_width, 360.0);
        assert_eq!(tiny.inner_height, 560.0);
        assert_eq!(tiny.pos_x, 0.0);
        assert_eq!(tiny.pos_y, 0.0);
    }

    #[test]
    fn frameless_windows_geometry_uses_total_1200x800_and_fits_scaled_screens() {
        let fhd = compute_window_geometry(0.0, 0.0, 1920.0, 1032.0, 0.0, 0.0);
        assert_eq!((fhd.inner_width, fhd.inner_height, fhd.pos_x, fhd.pos_y), (1200.0, 800.0, 360.0, 116.0));
        let laptop = compute_window_geometry(0.0, 0.0, 1366.0, 728.0, 0.0, 0.0);
        assert_eq!((laptop.inner_width, laptop.inner_height, laptop.pos_x, laptop.pos_y), (1200.0, 728.0, 83.0, 0.0));
        let scaled = compute_window_geometry(0.0, 0.0, 1280.0, 672.0, 0.0, 0.0);
        assert_eq!((scaled.inner_width, scaled.inner_height, scaled.pos_x, scaled.pos_y), (1200.0, 672.0, 40.0, 0.0));
    }
}
