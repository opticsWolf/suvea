//! Custom frameless title bar for Windows.
//!
//! Keeps `WS_OVERLAPPEDWINDOW` so Windows 11 rounded corners, drop shadow,
//! `Win+Arrow` snapping, drag-to-edge snapping, and `Alt+F4` all continue to
//! work natively. A thin `SetWindowLongPtrW` subclass collapses the standard
//! caption/frame via `WM_NCCALCSIZE` (clamping maximized windows to the
//! monitor's `rcWork` so the taskbar is never covered) and keeps DWM shadow via
//! `DwmExtendFrameIntoClientArea`. Resize handles inside the WebView forward
//! all eight directions to `tao`'s `drag_resize_window`.

use std::sync::atomic::{AtomicBool, AtomicIsize, Ordering};
use std::time::{Duration, Instant};

use dioxus::desktop::tao::platform::windows::WindowExtWindows;
use dioxus::desktop::tao::window::ResizeDirection;
use dioxus::prelude::*;

use crate::i18n::t;
use crate::ui::icons::LeafMark;

const GWL_WNDPROC: i32 = -4;
const WM_NCCALCSIZE: u32 = 0x0083;
const WM_NCHITTEST: u32 = 0x0084;
const WM_ERASEBKGND: u32 = 0x0014;
const WM_SYSCOMMAND: u32 = 0x0112;
const WM_GETMINMAXINFO: u32 = 0x0024;
const MONITOR_DEFAULTTONEAREST: u32 = 2;
const SWP_FRAMECHANGED: u32 = 0x0020;
const SWP_NOMOVE: u32 = 0x0002;
const SWP_NOSIZE: u32 = 0x0001;
const SWP_NOZORDER: u32 = 0x0004;
const SWP_NOACTIVATE: u32 = 0x0010;
const DWMWA_WINDOW_CORNER_PREFERENCE: u32 = 33;
const DWMWCP_ROUND: u32 = 2;
const SM_CXSIZEFRAME: i32 = 32;
const SM_CYSIZEFRAME: i32 = 33;
const SM_CXPADDEDBORDER: i32 = 92;

const HTLEFT: isize = 10;
const HTRIGHT: isize = 11;
const HTTOP: isize = 12;
const HTTOPLEFT: isize = 13;
const HTTOPRIGHT: isize = 14;
const HTBOTTOM: isize = 15;
const HTBOTTOMLEFT: isize = 16;
const HTBOTTOMRIGHT: isize = 17;

const SC_SIZE: usize = 0xF000;
const SC_MOVE: usize = 0xF010;
const SC_MAXIMIZE: usize = 0xF030;
const SC_RESTORE: usize = 0xF120;
const MF_BYCOMMAND: u32 = 0x0000;
const MF_ENABLED: u32 = 0x0000;
const MF_GRAYED: u32 = 0x0001;
const TPM_RIGHTBUTTON: u32 = 0x0002;
const TPM_RETURNCMD: u32 = 0x0100;

#[repr(C)]
#[derive(Clone, Copy)]
struct Rect {
    left: i32,
    top: i32,
    right: i32,
    bottom: i32,
}

#[repr(C)]
#[derive(Clone, Copy)]
struct Point {
    x: i32,
    y: i32,
}

#[repr(C)]
struct MonitorInfo {
    cb_size: u32,
    rc_monitor: Rect,
    rc_work: Rect,
    dw_flags: u32,
}

#[repr(C)]
struct NcCalcSizeParams {
    rgrc: [Rect; 3],
    lppos: isize,
}

#[repr(C)]
struct MinMaxInfo {
    pt_reserved: Point,
    pt_max_size: Point,
    pt_max_position: Point,
    pt_min_track_size: Point,
    pt_max_track_size: Point,
}

#[repr(C)]
struct Margins {
    cx_left_width: i32,
    cx_right_width: i32,
    cy_top_height: i32,
    cy_bottom_height: i32,
}

#[link(name = "user32")]
unsafe extern "system" {
    fn SetWindowLongPtrW(hwnd: isize, n_index: i32, dw_new_long: isize) -> isize;
    fn CallWindowProcW(
        lp_prev_wnd_func: isize,
        hwnd: isize,
        msg: u32,
        w_param: usize,
        l_param: isize,
    ) -> isize;
    fn SetWindowPos(
        hwnd: isize,
        h_wnd_insert_after: isize,
        x: i32,
        y: i32,
        cx: i32,
        cy: i32,
        u_flags: u32,
    ) -> i32;
    fn IsZoomed(hwnd: isize) -> i32;
    fn MonitorFromWindow(hwnd: isize, dw_flags: u32) -> isize;
    fn GetMonitorInfoW(h_monitor: isize, lpmi: *mut MonitorInfo) -> i32;
    fn GetWindowRect(hwnd: isize, lp_rect: *mut Rect) -> i32;
    fn GetDpiForWindow(hwnd: isize) -> u32;
    fn GetSystemMetricsForDpi(n_index: i32, dpi: u32) -> i32;
    fn GetSystemMenu(hwnd: isize, b_revert: i32) -> isize;
    fn EnableMenuItem(h_menu: isize, u_id_enable_item: u32, u_enable: u32) -> i32;
    fn GetCursorPos(lp_point: *mut Point) -> i32;
    fn TrackPopupMenu(
        h_menu: isize,
        u_flags: u32,
        x: i32,
        y: i32,
        n_reserved: i32,
        hwnd: isize,
        prc_rect: *const Rect,
    ) -> i32;
    fn PostMessageW(hwnd: isize, msg: u32, w_param: usize, l_param: isize) -> i32;
    fn GetDoubleClickTime() -> u32;
}

#[link(name = "dwmapi")]
unsafe extern "system" {
    fn DwmSetWindowAttribute(
        hwnd: isize,
        dw_attribute: u32,
        pv_attribute: *const u32,
        cb_attribute: u32,
    ) -> i32;
    fn DwmExtendFrameIntoClientArea(hwnd: isize, p_mar_inset: *const Margins) -> i32;
}

static PREV_WNDPROC: AtomicIsize = AtomicIsize::new(0);
static SUBCLASSED: AtomicBool = AtomicBool::new(false);
static SHOWN: AtomicBool = AtomicBool::new(false);

fn empty_rect() -> Rect {
    Rect {
        left: 0,
        top: 0,
        right: 0,
        bottom: 0,
    }
}

unsafe extern "system" fn frameless_wnd_proc(
    hwnd: isize,
    msg: u32,
    w_param: usize,
    l_param: isize,
) -> isize {
    let prev = PREV_WNDPROC.load(Ordering::Acquire);
    unsafe {
        match msg {
            WM_NCCALCSIZE if w_param != 0 => {
                // Collapse the standard Windows title bar and frame. When maximized,
                // clamp to the monitor work area so the taskbar stays visible and
                // nothing is clipped at any edge.
                if IsZoomed(hwnd) != 0 {
                    let hmon = MonitorFromWindow(hwnd, MONITOR_DEFAULTTONEAREST);
                    if hmon != 0 {
                        let mut info = MonitorInfo {
                            cb_size: std::mem::size_of::<MonitorInfo>() as u32,
                            rc_monitor: empty_rect(),
                            rc_work: empty_rect(),
                            dw_flags: 0,
                        };
                        if GetMonitorInfoW(hmon, &mut info) != 0 {
                            let params = &mut *(l_param as *mut NcCalcSizeParams);
                            params.rgrc[0] = info.rc_work;
                        }
                    }
                }
                0
            }
            WM_GETMINMAXINFO => {
                let res = CallWindowProcW(prev, hwnd, msg, w_param, l_param);
                let hmon = MonitorFromWindow(hwnd, MONITOR_DEFAULTTONEAREST);
                if hmon != 0 && l_param != 0 {
                    let mut info = MonitorInfo {
                        cb_size: std::mem::size_of::<MonitorInfo>() as u32,
                        rc_monitor: empty_rect(),
                        rc_work: empty_rect(),
                        dw_flags: 0,
                    };
                    if GetMonitorInfoW(hmon, &mut info) != 0 {
                        let mmi = &mut *(l_param as *mut MinMaxInfo);
                        mmi.pt_max_position.x = info.rc_work.left - info.rc_monitor.left;
                        mmi.pt_max_position.y = info.rc_work.top - info.rc_monitor.top;
                        mmi.pt_max_size.x = info.rc_work.right - info.rc_work.left;
                        mmi.pt_max_size.y = info.rc_work.bottom - info.rc_work.top;
                    }
                }
                res
            }
            WM_ERASEBKGND => 1,
            WM_NCHITTEST => {
                let hit = CallWindowProcW(prev, hwnd, msg, w_param, l_param);
                if IsZoomed(hwnd) != 0 {
                    return hit;
                }
                // Also provide native resize hit-testing on the outer edge in case
                // a pointer event lands outside the WebView surface.
                let x = (l_param as u32 & 0xFFFF) as i16 as i32;
                let y = ((l_param as u32 >> 16) & 0xFFFF) as i16 as i32;
                let mut wr = empty_rect();
                if GetWindowRect(hwnd, &mut wr) != 0 {
                    let dpi = GetDpiForWindow(hwnd).max(96);
                    let border_x =
                        (GetSystemMetricsForDpi(SM_CXSIZEFRAME, dpi)
                            + GetSystemMetricsForDpi(SM_CXPADDEDBORDER, dpi))
                        .max(6);
                    let border_y =
                        (GetSystemMetricsForDpi(SM_CYSIZEFRAME, dpi)
                            + GetSystemMetricsForDpi(SM_CXPADDEDBORDER, dpi))
                        .max(6);
                    let left = x < wr.left + border_x;
                    let right = x >= wr.right - border_x;
                    let top = y < wr.top + border_y;
                    let bottom = y >= wr.bottom - border_y;
                    if top && left {
                        return HTTOPLEFT;
                    } else if top && right {
                        return HTTOPRIGHT;
                    } else if bottom && left {
                        return HTBOTTOMLEFT;
                    } else if bottom && right {
                        return HTBOTTOMRIGHT;
                    } else if left {
                        return HTLEFT;
                    } else if right {
                        return HTRIGHT;
                    } else if top {
                        return HTTOP;
                    } else if bottom {
                        return HTBOTTOM;
                    }
                }
                hit
            }
            _ => CallWindowProcW(prev, hwnd, msg, w_param, l_param),
        }
    }
}

/// Install the frameless Win32 subclass, rounded corners, and DWM shadow once.
pub(crate) fn install_frameless() {
    if SUBCLASSED.swap(true, Ordering::AcqRel) {
        return;
    }
    let win = dioxus::desktop::window();
    let hwnd = win.window.hwnd();
    if hwnd == 0 {
        SUBCLASSED.store(false, Ordering::Release);
        return;
    }
    // SAFETY: Subclassing the app's own top-level HWND on the UI thread.
    unsafe {
        let prev = SetWindowLongPtrW(hwnd, GWL_WNDPROC, frameless_wnd_proc as *const () as isize);
        PREV_WNDPROC.store(prev, Ordering::Release);

        let round = DWMWCP_ROUND;
        let _ = DwmSetWindowAttribute(
            hwnd,
            DWMWA_WINDOW_CORNER_PREFERENCE,
            &round,
            std::mem::size_of::<u32>() as u32,
        );
        // A 1 px bottom margin keeps the Windows 11 drop shadow without drawing
        // any visible frame around the custom title bar.
        let margins = Margins {
            cx_left_width: 0,
            cx_right_width: 0,
            cy_top_height: 0,
            cy_bottom_height: 1,
        };
        let _ = DwmExtendFrameIntoClientArea(hwnd, &margins);
        let _ = SetWindowPos(
            hwnd,
            0,
            0,
            0,
            0,
            0,
            SWP_FRAMECHANGED | SWP_NOMOVE | SWP_NOSIZE | SWP_NOZORDER | SWP_NOACTIVATE,
        );
        // Re-apply the exact frameless 1200 x 800 (clamped to work area)
        // size and centered position now that WM_NCCALCSIZE collapsed the
        // native borders (otherwise the client expands by the old frame size).
        if let Some((wx, wy, ww, wh, _fw, _fh)) = crate::primary_work_area_and_frame_logical() {
            let g = crate::compute_window_geometry(wx, wy, ww, wh, 0.0, 0.0);
            let dpi = GetDpiForWindow(hwnd).max(96);
            let scale = dpi as f64 / 96.0;
            let _ = SetWindowPos(
                hwnd,
                0,
                (g.pos_x * scale).round() as i32,
                (g.pos_y * scale).round() as i32,
                (g.inner_width * scale).round() as i32,
                (g.inner_height * scale).round() as i32,
                SWP_NOZORDER | SWP_NOACTIVATE | SWP_FRAMECHANGED,
            );
        }
    }
}

/// Reveal the initially hidden window once the custom frame is installed and
/// the WebView has painted its first frame (prevents white / native-frame flash).
pub(crate) fn reveal_after_first_paint() {
    if SHOWN.swap(true, Ordering::AcqRel) {
        return;
    }
    install_frameless();
    spawn(async move {
        // Wait for one frame in the WebView so theme background colors are painted.
        let _ = dioxus::document::eval(
            "new Promise(r => requestAnimationFrame(() => requestAnimationFrame(r)))",
        )
        .await;
        dioxus::desktop::window().set_visible(true);
    });
}

/// Open the native Windows window menu (Move / Size / Minimize / Maximize /
/// Restore / Close) at the current cursor position.
pub(crate) fn show_system_menu() {
    let win = dioxus::desktop::window();
    let hwnd = win.window.hwnd();
    if hwnd == 0 {
        return;
    }
    // SAFETY: Standard Win32 system menu popup for the app's own HWND.
    unsafe {
        let hmenu = GetSystemMenu(hwnd, 0);
        if hmenu == 0 {
            return;
        }
        let zoomed = IsZoomed(hwnd) != 0;
        let _ = EnableMenuItem(
            hmenu,
            SC_RESTORE as u32,
            MF_BYCOMMAND | if zoomed { MF_ENABLED } else { MF_GRAYED },
        );
        let _ = EnableMenuItem(
            hmenu,
            SC_MAXIMIZE as u32,
            MF_BYCOMMAND | if zoomed { MF_GRAYED } else { MF_ENABLED },
        );
        let _ = EnableMenuItem(
            hmenu,
            SC_MOVE as u32,
            MF_BYCOMMAND | if zoomed { MF_GRAYED } else { MF_ENABLED },
        );
        let _ = EnableMenuItem(
            hmenu,
            SC_SIZE as u32,
            MF_BYCOMMAND | if zoomed { MF_GRAYED } else { MF_ENABLED },
        );
        let mut pt = Point { x: 0, y: 0 };
        if GetCursorPos(&mut pt) != 0 {
            let cmd = TrackPopupMenu(
                hmenu,
                TPM_RIGHTBUTTON | TPM_RETURNCMD,
                pt.x,
                pt.y,
                0,
                hwnd,
                std::ptr::null(),
            );
            if cmd != 0 {
                let _ = PostMessageW(hwnd, WM_SYSCOMMAND, cmd as usize, 0);
            }
        }
    }
}

/// Slim custom title bar plus invisible eight-way resize strips. Place this as
/// the **last** child inside `.app-shell` so pressing Tab visits the page first.
#[component]
pub fn WindowsTitleBar(locale: String, show_brand: bool) -> Element {
    let mut is_maximized = use_signal(|| dioxus::desktop::window().is_maximized());
    let mut is_focused = use_signal(|| dioxus::desktop::window().is_focused());
    let mut last_down = use_signal(|| None::<(Instant, f64, f64)>);

    use_effect(|| {
        reveal_after_first_paint();
    });

    dioxus::desktop::use_wry_event_handler(move |event, _| {
        use dioxus::desktop::tao::event::Event;
        use dioxus::desktop::WindowEvent;
        match event {
            Event::WindowEvent {
                event: WindowEvent::Focused(focused),
                ..
            } => {
                if *is_focused.peek() != *focused {
                    is_focused.set(*focused);
                }
            }
            Event::WindowEvent {
                event: WindowEvent::Resized(_) | WindowEvent::Moved(_),
                ..
            } => {
                let zoomed = dioxus::desktop::window().is_maximized();
                if *is_maximized.peek() != zoomed {
                    is_maximized.set(zoomed);
                }
            }
            _ => {}
        }
    });

    let maximized = is_maximized();
    let focused = is_focused();
    let bar_class = match (focused, show_brand) {
        (true, true) => "win-tb has-brand",
        (true, false) => "win-tb",
        (false, true) => "win-tb is-inactive has-brand",
        (false, false) => "win-tb is-inactive",
    };
    let min_label = t(&locale, "win.minimize");
    let max_label = t(
        &locale,
        if maximized {
            "win.restore"
        } else {
            "win.maximize"
        },
    );
    let close_label = t(&locale, "win.close");

    let start_resize = move |dir: ResizeDirection| {
        move |ev: MouseEvent| {
            if ev.data().trigger_button() == Some(dioxus::html::input_data::MouseButton::Primary) {
                ev.prevent_default();
                ev.stop_propagation();
                let _ = dioxus::desktop::window().drag_resize_window(dir);
            }
        }
    };

    rsx! {
        if !maximized {
            div { class: "win-rsz win-rsz-n", onmousedown: start_resize(ResizeDirection::North) }
            div { class: "win-rsz win-rsz-s", onmousedown: start_resize(ResizeDirection::South) }
            div { class: "win-rsz win-rsz-w", onmousedown: start_resize(ResizeDirection::West) }
            div { class: "win-rsz win-rsz-e", onmousedown: start_resize(ResizeDirection::East) }
            div { class: "win-rsz win-rsz-nw", onmousedown: start_resize(ResizeDirection::NorthWest) }
            div { class: "win-rsz win-rsz-ne", onmousedown: start_resize(ResizeDirection::NorthEast) }
            div { class: "win-rsz win-rsz-sw", onmousedown: start_resize(ResizeDirection::SouthWest) }
            div { class: "win-rsz win-rsz-se", onmousedown: start_resize(ResizeDirection::SouthEast) }
        }
        header {
            class: "{bar_class}",
            "data-testid": "window-titlebar",
            "data-maximized": if maximized { "true" } else { "false" },
            "data-focused": if focused { "true" } else { "false" },
            div {
                class: "win-tb-drag",
                onmousedown: move |ev: MouseEvent| {
                    if ev.data().trigger_button() != Some(dioxus::html::input_data::MouseButton::Primary) {
                        return;
                    }
                    let coords = ev.data().client_coordinates();
                    let now = Instant::now();
                    // SAFETY: `GetDoubleClickTime` takes no arguments.
                    let dbl = Duration::from_millis(unsafe { GetDoubleClickTime() } as u64);
                    let prev = *last_down.peek();
                    if let Some((prev_t, px, py)) = prev {
                        if now.duration_since(prev_t) <= dbl
                            && (coords.x - px).abs() <= 6.0
                            && (coords.y - py).abs() <= 6.0
                        {
                            last_down.set(None);
                            let win = dioxus::desktop::window();
                            let next = !win.is_maximized();
                            win.set_maximized(next);
                            is_maximized.set(next);
                            return;
                        }
                    }
                    last_down.set(Some((now, coords.x, coords.y)));
                    let _ = dioxus::desktop::window().drag_window();
                },
                oncontextmenu: move |ev: MouseEvent| {
                    ev.prevent_default();
                    show_system_menu();
                },
                div { class: "win-tb-brand", aria_hidden: "true",
                    LeafMark {}
                    span { class: "win-tb-title", "{t(&locale, \"app.title\")}" }
                }
            }
            div { class: "win-tb-btns",
                button {
                    class: "win-tb-btn",
                    r#type: "button",
                    "data-testid": "win-min",
                    aria_label: "{min_label}",
                    onmousedown: move |ev| ev.stop_propagation(),
                    onclick: move |_| {
                        dioxus::desktop::window().set_minimized(true);
                    },
                    svg { width: "10", height: "10", view_box: "0 0 10 10", "aria-hidden": "true",
                        path { d: "M0 5H10", stroke: "currentColor", stroke_width: "1" }
                    }
                }
                button {
                    class: "win-tb-btn",
                    r#type: "button",
                    "data-testid": "win-max",
                    aria_label: "{max_label}",
                    onmousedown: move |ev| ev.stop_propagation(),
                    onclick: move |_| {
                        let win = dioxus::desktop::window();
                        let next = !win.is_maximized();
                        win.set_maximized(next);
                        is_maximized.set(next);
                    },
                    if maximized {
                        svg { width: "10", height: "10", view_box: "0 0 10 10", fill: "none", "aria-hidden": "true",
                            path { d: "M2.5 2.5V0.5H9.5V7.5H7.5", stroke: "currentColor", stroke_width: "1" }
                            rect { x: "0.5", y: "2.5", width: "7", height: "7", stroke: "currentColor", stroke_width: "1" }
                        }
                    } else {
                        svg { width: "10", height: "10", view_box: "0 0 10 10", fill: "none", "aria-hidden": "true",
                            rect { x: "0.5", y: "0.5", width: "9", height: "9", stroke: "currentColor", stroke_width: "1" }
                        }
                    }
                }
                button {
                    class: "win-tb-btn win-tb-close",
                    r#type: "button",
                    "data-testid": "win-close",
                    aria_label: "{close_label}",
                    onmousedown: move |ev| ev.stop_propagation(),
                    onclick: move |_| {
                        dioxus::desktop::window().close();
                    },
                    svg { width: "10", height: "10", view_box: "0 0 10 10", "aria-hidden": "true",
                        path { d: "M0.5 0.5L9.5 9.5M9.5 0.5L0.5 9.5", stroke: "currentColor", stroke_width: "1" }
                    }
                }
            }
        }
    }
}
