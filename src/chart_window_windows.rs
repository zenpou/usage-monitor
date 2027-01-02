#![allow(unsafe_op_in_unsafe_fn)]
//! Window showing how the percentages changed. Used from the UI thread only.
use crate::{
    appearance::Appearance,
    chart::{self, MIN, SIZE, Shape},
    engine::{now, read, save},
    history::{self, History},
    view::Row,
    widget::{draw_text, rgb, wide},
};
use std::{cell::RefCell, ptr::null, ptr::null_mut, time::SystemTime};
use windows_sys::Win32::{
    Foundation::{HWND, LPARAM, RECT, WPARAM},
    Graphics::Gdi::*,
    System::LibraryLoader::GetModuleHandleW,
    UI::{
        Input::KeyboardAndMouse::{TME_LEAVE, TRACKMOUSEEVENT, TrackMouseEvent},
        WindowsAndMessaging::*,
    },
};

const WM_MOUSELEAVE: u32 = 0x02a3;

struct State {
    window: HWND,
    rows: Vec<Row>,
    history: History,
    read: Option<SystemTime>,
    days: i64,
    cursor: Option<(f64, f64)>,
}
thread_local! {
    static STATE: RefCell<State> = RefCell::new(State {
        window: null_mut(),
        rows: vec![],
        history: History::new(),
        read: None,
        days: 1,
        cursor: None,
    });
}
fn with<T>(f: impl FnOnce(&mut State) -> T) -> T {
    STATE.with_borrow_mut(f)
}
fn reload() {
    let rows = crate::view::rows(&crate::snapshot());
    with(|s| {
        s.rows = rows;
        let changed = history::changed();
        if s.read.is_none() || s.read != changed {
            s.history = history::load();
            s.read = changed;
        }
    });
}

unsafe fn paint(window: HWND) {
    let mut ps = PAINTSTRUCT::default();
    let target = BeginPaint(window, &mut ps);
    let mut client = RECT::default();
    GetClientRect(window, &mut client);
    let (w, h) = (client.right, client.bottom);
    let hdc = CreateCompatibleDC(target);
    let bitmap = CreateCompatibleBitmap(target, w.max(1), h.max(1));
    if !hdc.is_null() && !bitmap.is_null() {
        let old = SelectObject(hdc, bitmap);
        let shapes = with(|s| {
            chart::scene(&chart::View {
                size: (w as f64, h as f64),
                background: Appearance::from_json(&read("widget.json")).rgb,
                rows: &s.rows,
                history: &s.history,
                days: s.days,
                now: now(),
                gap: history::gap(crate::interval()),
                cursor: s.cursor,
            })
        });
        let brush = GetStockObject(DC_BRUSH);
        for shape in &shapes {
            let (Shape::Rect { area, color } | Shape::Text { area, color, .. }) = shape;
            let [x, y, w, h] = *area;
            let mut rect = RECT {
                left: x.round() as i32,
                top: y.round() as i32,
                right: (x + w).round() as i32,
                bottom: (y + h).round() as i32,
            };
            let color = rgb(color[0], color[1], color[2]);
            match shape {
                Shape::Rect { .. } => {
                    SetDCBrushColor(hdc, color);
                    FillRect(hdc, &rect, brush as HBRUSH);
                }
                Shape::Text {
                    text,
                    size,
                    bold,
                    right,
                    ..
                } => {
                    let align = if *right { DT_RIGHT } else { DT_LEFT };
                    draw_text(hdc, text, &mut rect, *size as i32, color, *bold, align);
                }
            }
        }
        BitBlt(target, 0, 0, w, h, hdc, 0, 0, SRCCOPY);
        SelectObject(hdc, old);
    }
    DeleteObject(bitmap);
    DeleteDC(hdc);
    EndPaint(window, &ps);
}

unsafe extern "system" fn wnd_proc(
    window: HWND,
    message: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> isize {
    let position = || {
        let part = |n: isize| n as u16 as i16 as f64;
        (part(lparam), part(lparam >> 16))
    };
    match message {
        WM_PAINT => {
            paint(window);
            return 0;
        }
        WM_ERASEBKGND => return 1,
        WM_GETMINMAXINFO => {
            let info = &mut *(lparam as *mut MINMAXINFO);
            let (w, h) = outer(MIN);
            info.ptMinTrackSize.x = w;
            info.ptMinTrackSize.y = h;
            return 0;
        }
        WM_TIMER => reload(),
        WM_MOUSEMOVE => {
            let mut track = TRACKMOUSEEVENT {
                cbSize: size_of::<TRACKMOUSEEVENT>() as u32,
                dwFlags: TME_LEAVE,
                hwndTrack: window,
                dwHoverTime: 0,
            };
            TrackMouseEvent(&mut track);
            with(|s| s.cursor = Some(position()));
        }
        WM_MOUSELEAVE => with(|s| s.cursor = None),
        WM_LBUTTONDOWN => {
            let Some(days) = chart::clicked(position()) else {
                return 0;
            };
            with(|s| s.days = days);
            let mut prefs = read("widget.json");
            if !prefs.is_object() {
                prefs = serde_json::json!({});
            }
            prefs["history_days"] = days.into();
            let _ = save("widget.json", &prefs);
        }
        WM_DESTROY => {
            with(|s| {
                s.window = null_mut();
                s.history.clear();
                s.read = None;
                s.cursor = None;
            });
            return 0;
        }
        _ => return DefWindowProcW(window, message, wparam, lparam),
    }
    InvalidateRect(window, null(), 0);
    0
}

/// Window size for the given drawing area.
unsafe fn outer((w, h): (f64, f64)) -> (i32, i32) {
    let mut r = RECT {
        left: 0,
        top: 0,
        right: w as i32,
        bottom: h as i32,
    };
    AdjustWindowRectEx(&mut r, WS_OVERLAPPEDWINDOW, 0, 0);
    (r.right - r.left, r.bottom - r.top)
}

pub fn open() {
    unsafe {
        let window = with(|s| s.window);
        if !window.is_null() {
            ShowWindow(
                window,
                if IsIconic(window) != 0 {
                    SW_RESTORE
                } else {
                    SW_SHOW
                },
            );
            SetForegroundWindow(window);
            return;
        }
        with(|s| s.days = chart::period(&read("widget.json")["history_days"]));
        reload();
        let instance = GetModuleHandleW(null());
        let class = wide("UsageMonitorHistoryWindow");
        let icon = LoadIconW(instance, 101usize as *const u16);
        RegisterClassExW(&WNDCLASSEXW {
            cbSize: size_of::<WNDCLASSEXW>() as u32,
            style: CS_HREDRAW | CS_VREDRAW,
            lpfnWndProc: Some(wnd_proc),
            cbClsExtra: 0,
            cbWndExtra: 0,
            hInstance: instance,
            hIcon: icon,
            hCursor: LoadCursorW(null_mut(), IDC_ARROW),
            hbrBackground: null_mut(),
            lpszMenuName: null(),
            lpszClassName: class.as_ptr(),
            hIconSm: icon,
        });
        let (w, h) = outer(SIZE);
        let window = CreateWindowExW(
            0,
            class.as_ptr(),
            wide("使用率の推移 - Usage Monitor").as_ptr(),
            WS_OVERLAPPEDWINDOW,
            CW_USEDEFAULT,
            CW_USEDEFAULT,
            w,
            h,
            null_mut(),
            null_mut(),
            instance,
            null(),
        );
        if window.is_null() {
            return;
        }
        with(|s| s.window = window);
        SetTimer(window, 1, 10_000, None);
        ShowWindow(window, SW_SHOW);
        SetForegroundWindow(window);
    }
}
