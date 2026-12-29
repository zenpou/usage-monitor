#![allow(unsafe_op_in_unsafe_fn)]
//! Small native Windows usage widget.
//!
//! The collector owns the data and this module only consumes its public
//! snapshot.  It deliberately never receives credentials, provider responses,
//! or log contents.  The four hooks used below are supplied by `main.rs`:
//! `snapshot`, `refresh`, `settings`, `login`, and `add`.

#[cfg(not(windows))]
pub fn show() {}

#[cfg(windows)]
mod windows_widget {
    use serde_json::Value;
    use std::sync::{Mutex, OnceLock};
    use std::time::{SystemTime, UNIX_EPOCH};
    use windows_sys::Win32::Foundation::{COLORREF, HINSTANCE, HWND, LPARAM, POINT, RECT, WPARAM};
    use windows_sys::Win32::Graphics::Gdi::{
        BeginPaint, CreateFontW, CreateSolidBrush, DEFAULT_CHARSET, DEFAULT_PITCH, DEFAULT_QUALITY,
        DT_END_ELLIPSIS, DT_LEFT, DT_NOPREFIX, DT_SINGLELINE, DT_VCENTER, DeleteObject, DrawTextW,
        EndPaint, FF_DONTCARE, FW_BOLD, FW_NORMAL, FillRect, HBRUSH, HDC, HFONT, HGDIOBJ,
        InvalidateRect, MM_ANISOTROPIC, OUT_DEFAULT_PRECIS, PAINTSTRUCT, SelectObject, SetBkMode,
        SetMapMode, SetTextColor, SetViewportExtEx, SetWindowExtEx, TRANSPARENT, UpdateWindow,
    };
    use windows_sys::Win32::System::LibraryLoader::GetModuleHandleW;
    use windows_sys::Win32::UI::Shell::{
        NIF_ICON, NIF_MESSAGE, NIF_TIP, NIM_ADD, NIM_DELETE, NOTIFYICONDATAW, Shell_NotifyIconW,
    };
    use windows_sys::Win32::UI::WindowsAndMessaging::{
        AppendMenuW, CreatePopupMenu, CreateWindowExW, DefWindowProcW, DestroyMenu, DestroyWindow,
        DispatchMessageW, GetClientRect, GetCursorPos, GetMessageW, IDC_ARROW, LoadCursorW,
        LoadIconW, MF_SEPARATOR, MF_STRING, PostQuitMessage, RegisterClassExW, SW_HIDE, SW_SHOW,
        SetForegroundWindow, SetTimer, ShowWindow, TPM_NONOTIFY, TPM_RETURNCMD, TPM_RIGHTBUTTON,
        TrackPopupMenu, TranslateMessage, WM_CLOSE, WM_COMMAND, WM_DESTROY, WM_EXITSIZEMOVE,
        WM_GETMINMAXINFO, WM_LBUTTONDBLCLK, WM_NCCALCSIZE, WM_NCCREATE, WM_NCHITTEST, WM_PAINT,
        WM_RBUTTONUP, WM_TIMER, WM_USER, WNDCLASSEXW, WS_CAPTION, WS_EX_APPWINDOW,
        WS_EX_TOOLWINDOW, WS_MINIMIZEBOX, WS_OVERLAPPED, WS_SYSMENU, WS_THICKFRAME,
    };

    use crate::appearance::Appearance;
    use windows_sys::Win32::{
        Foundation::SIZE,
        Graphics::Gdi::{
            AC_SRC_ALPHA, AC_SRC_OVER, BI_RGB, BITMAPINFO, BLENDFUNCTION, CreateCompatibleDC,
            CreateDIBSection, DIB_RGB_COLORS, DeleteDC, GdiFlush,
        },
        UI::WindowsAndMessaging::{MF_POPUP, ULW_ALPHA, UpdateLayeredWindow, WS_EX_LAYERED},
    };
    const COLORS: [[u8; 3]; 4] = [[17, 23, 31], [12, 35, 62], [22, 49, 44], [54, 33, 63]];
    const OPACITY: [u8; 6] = [100, 92, 80, 60, 35, 0];
    const RADII: [u32; 4] = [0, 10, 20, 32];
    const CLASS_NAME: &str = "UsageMonitorPublicWindow";
    const TITLE: &str = "Usage Monitor Public";
    const TIMER_ID: usize = 17;
    const TRAY_ID: u32 = 1;
    const TRAY_MESSAGE: u32 = WM_USER + 17;
    const CMD_REFRESH: u32 = 1001;
    const CMD_SETTINGS: u32 = 1002;
    use windows_sys::Win32::UI::WindowsAndMessaging::{
        GWL_EXSTYLE, GWL_STYLE, GetWindowLongW, GetWindowRect, HTBOTTOM, HTBOTTOMLEFT,
        HTBOTTOMRIGHT, HTCAPTION, HTCLIENT, HTLEFT, HTRIGHT, HTTOP, HTTOPLEFT, HTTOPRIGHT,
        HWND_NOTOPMOST, HWND_TOPMOST, IsIconic, IsWindowVisible, MF_CHECKED, MINMAXINFO,
        SW_RESTORE, SWP_FRAMECHANGED, SWP_NOACTIVATE, SWP_NOMOVE, SWP_NOSIZE, SWP_NOZORDER,
        SendMessageW, SetWindowLongW, SetWindowPos, WM_LBUTTONDOWN, WM_NCLBUTTONDOWN,
        WS_EX_TOPMOST, WS_POPUP,
    };
    const CMD_SWITCHER: u32 = 1013;
    fn switcher_style(ex: u32, enabled: bool) -> u32 {
        (ex & !(WS_EX_APPWINDOW | WS_EX_TOOLWINDOW))
            | if enabled {
                WS_EX_APPWINDOW
            } else {
                WS_EX_TOOLWINDOW
            }
    }
    unsafe fn in_switcher(w: HWND) -> bool {
        GetWindowLongW(w, GWL_EXSTYLE) as u32 & WS_EX_APPWINDOW != 0
    }
    unsafe fn toggle_switcher(w: HWND) {
        let show = IsWindowVisible(w) != 0;
        let enabled = !in_switcher(w);
        // Let Explorer remove the old taskbar entry before changing styles.
        if show {
            ShowWindow(w, SW_HIDE);
        }
        let ex = GetWindowLongW(w, GWL_EXSTYLE) as u32;
        SetWindowLongW(w, GWL_EXSTYLE, switcher_style(ex, enabled) as i32);
        SetWindowPos(
            w,
            std::ptr::null_mut(),
            0,
            0,
            0,
            0,
            SWP_NOMOVE | SWP_NOSIZE | SWP_NOZORDER | SWP_NOACTIVATE | SWP_FRAMECHANGED,
        );
        if show {
            ShowWindow(w, SW_SHOW);
        }
        InvalidateRect(w, std::ptr::null(), 1);
        remember(w);
    }
    const CMD_TOP: u32 = 1010;
    const CMD_FRAME: u32 = 1011;
    const CMD_SHOW: u32 = 1012;
    unsafe fn top(w: HWND) -> bool {
        GetWindowLongW(w, GWL_EXSTYLE) as u32 & WS_EX_TOPMOST != 0
    }
    unsafe fn bare(w: HWND) -> bool {
        GetWindowLongW(w, GWL_STYLE) as u32 & WS_CAPTION == 0
    }
    unsafe fn visible(w: HWND) -> bool {
        IsWindowVisible(w) != 0 && IsIconic(w) == 0
    }

    fn clamp_dimension(value: i64, minimum: i32, maximum: i32) -> i32 {
        value.clamp(minimum as i64, maximum as i64) as i32
    }

    fn saved_size(prefs: &Value) -> (i32, i32) {
        let width = prefs["width"].as_i64().map_or(BASE_WIDTH, |value| {
            clamp_dimension(value, MIN_WIDTH, MAX_WIDTH)
        });
        let height = prefs["height"].as_i64().map_or(BASE_HEIGHT, |value| {
            clamp_dimension(value, MIN_HEIGHT, MAX_HEIGHT)
        });
        (width, height)
    }

    unsafe fn window_size(w: HWND) -> Option<(i32, i32)> {
        let mut rect = RECT::default();
        if GetWindowRect(w, &mut rect) == 0 {
            return None;
        }
        Some((rect.right - rect.left, rect.bottom - rect.top))
    }

    unsafe fn resize_to(w: HWND, width: i32, height: i32) {
        let width = clamp_dimension(width as i64, MIN_WIDTH, MAX_WIDTH);
        let height = clamp_dimension(height as i64, MIN_HEIGHT, MAX_HEIGHT);
        SetWindowPos(
            w,
            std::ptr::null_mut(),
            0,
            0,
            width,
            height,
            SWP_NOMOVE | SWP_NOZORDER | SWP_NOACTIVATE | SWP_FRAMECHANGED,
        );
        remember(w);
        InvalidateRect(w, std::ptr::null(), 1);
    }

    unsafe fn apply(w: HWND, pin: bool, no_frame: bool) {
        let style = GetWindowLongW(w, GWL_STYLE) as u32;
        let frame = WS_CAPTION | WS_SYSMENU | WS_MINIMIZEBOX | WS_THICKFRAME;
        let style = if no_frame {
            (style & !frame) | WS_POPUP | WS_THICKFRAME
        } else {
            (style & !WS_POPUP) | frame
        };
        SetWindowLongW(w, GWL_STYLE, style as i32);
        let ex = GetWindowLongW(w, GWL_EXSTYLE) as u32;
        SetWindowLongW(
            w,
            GWL_EXSTYLE,
            if no_frame {
                ex | WS_EX_LAYERED
            } else {
                ex & !WS_EX_LAYERED
            } as i32,
        );
        SetWindowPos(
            w,
            if pin { HWND_TOPMOST } else { HWND_NOTOPMOST },
            0,
            0,
            0,
            0,
            SWP_NOMOVE | SWP_NOSIZE | SWP_FRAMECHANGED | SWP_NOACTIVATE,
        );
        InvalidateRect(w, std::ptr::null(), 1);
    }
    unsafe fn remember(w: HWND) {
        let mut prefs = crate::engine::read("widget.json");
        if !prefs.is_object() {
            prefs = serde_json::json!({});
        }
        prefs["show_in_alt_tab"] = in_switcher(w).into();
        prefs["topmost"] = top(w).into();
        prefs["borderless"] = bare(w).into();
        prefs["visible"] = visible(w).into();
        if let Some((width, height)) = window_size(w) {
            prefs["width"] = width.into();
            prefs["height"] = height.into();
        }
        let _ = crate::engine::save("widget.json", &prefs);
    }
    unsafe fn reveal(w: HWND) {
        ShowWindow(w, SW_RESTORE);
        SetForegroundWindow(w);
        UpdateWindow(w);
        remember(w);
    }
    const CMD_HIDE: u32 = 1003;
    const CMD_EXIT: u32 = 1004;
    const CMD_PREVIOUS: u32 = 1005;
    const CMD_NEXT: u32 = 1006;
    const CMD_LOGIN_BASE: u32 = 2000;
    const CMD_ADD_CODEX: u32 = 3001;
    const CMD_ADD_CLAUDE: u32 = 3002;
    const CMD_ADD_ANTIGRAVITY: u32 = 3003;
    const CMD_RESET_SIZE: u32 = 4040;
    const CMD_SIZE_SMALL: u32 = 4041;
    const CMD_SIZE_STANDARD: u32 = 4042;
    const CMD_SIZE_LARGE: u32 = 4043;
    const BASE_WIDTH: i32 = 634;
    const BASE_HEIGHT: i32 = 490;
    const MIN_WIDTH: i32 = 360;
    const MIN_HEIGHT: i32 = 260;
    const MAX_WIDTH: i32 = 4096;
    const MAX_HEIGHT: i32 = 4096;

    #[derive(Clone, Default)]
    struct Limit {
        used: Option<i64>,
        reset: Option<i64>,
    }

    #[derive(Clone, Default)]
    struct Row {
        id: String,
        provider: String,
        name: String,
        five_hour: Limit,
        seven_day: Limit,
        source: String,
        at: i64,
    }

    #[derive(Default)]
    struct AppState {
        rows: Vec<Row>,
        page: usize,
    }

    static STATE: OnceLock<Mutex<AppState>> = OnceLock::new();

    fn state() -> &'static Mutex<AppState> {
        STATE.get_or_init(|| Mutex::new(AppState::default()))
    }

    fn now() -> i64 {
        SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map(|duration| duration.as_secs() as i64)
            .unwrap_or(0)
    }

    fn wide(value: &str) -> Vec<u16> {
        value.encode_utf16().chain(std::iter::once(0)).collect()
    }

    fn text(value: &Value) -> String {
        value.as_str().unwrap_or_default().to_string()
    }

    fn integer(value: &Value) -> Option<i64> {
        value
            .as_i64()
            .or_else(|| value.as_f64().map(|n| n.round() as i64))
    }

    fn limit(value: &Value) -> Limit {
        Limit {
            used: integer(&value["used"]),
            reset: integer(&value["reset"]),
        }
    }

    fn rows_from_snapshot(snapshot: &Value) -> Vec<Row> {
        let source = snapshot
            .as_array()
            .cloned()
            .or_else(|| snapshot.get("accounts").and_then(Value::as_array).cloned())
            .unwrap_or_default();
        source
            .into_iter()
            .filter_map(|item| {
                let id = text(&item["id"]);
                if id.is_empty() {
                    return None;
                }
                let provider = text(&item["provider"]);
                let name = {
                    let explicit = text(&item["name"]);
                    if explicit.is_empty() {
                        if provider.is_empty() {
                            id.clone()
                        } else {
                            provider.clone()
                        }
                    } else {
                        explicit
                    }
                };
                Some(Row {
                    id,
                    provider,
                    name,
                    five_hour: limit(&item["five_hour"]),
                    seven_day: limit(&item["seven_day"]),
                    source: text(&item["source"]),
                    at: item["at"].as_i64().unwrap_or(0),
                })
            })
            .collect()
    }

    /// Re-read the public usage snapshot.  Provider refreshes run in the
    /// collector, so the widget has no path to credentials.
    pub fn reload() {
        let rows = rows_from_snapshot(&crate::snapshot());
        if let Ok(mut app) = state().lock() {
            app.rows = rows;
            let pages = (app.rows.len() + 5) / 6;
            if pages > 0 {
                app.page = app.page.min(pages - 1);
            } else {
                app.page = 0;
            }
        }
    }

    fn rgb(red: u8, green: u8, blue: u8) -> COLORREF {
        red as u32 | ((green as u32) << 8) | ((blue as u32) << 16)
    }

    unsafe fn draw_text(
        hdc: HDC,
        value: &str,
        rect: &mut RECT,
        size: i32,
        color: COLORREF,
        bold: bool,
    ) {
        let font_name = wide("Yu Gothic UI");
        let font: HFONT = CreateFontW(
            -size,
            0,
            0,
            0,
            if bold {
                FW_BOLD as i32
            } else {
                FW_NORMAL as i32
            },
            0,
            0,
            0,
            DEFAULT_CHARSET as u32,
            OUT_DEFAULT_PRECIS as u32,
            0,
            DEFAULT_QUALITY as u32,
            (DEFAULT_PITCH | FF_DONTCARE) as u32,
            font_name.as_ptr(),
        );
        let old = SelectObject(hdc, font as HGDIOBJ);
        SetBkMode(hdc, TRANSPARENT as i32);
        SetTextColor(hdc, color);
        let value = wide(value);
        DrawTextW(
            hdc,
            value.as_ptr(),
            value.len().saturating_sub(1) as i32,
            rect,
            DT_LEFT | DT_SINGLELINE | DT_VCENTER | DT_END_ELLIPSIS | DT_NOPREFIX,
        );
        SelectObject(hdc, old);
        if !font.is_null() {
            DeleteObject(font as HGDIOBJ);
        }
    }

    unsafe fn bar(hdc: HDC, x: i32, y: i32, width: i32, used: Option<i64>, color: COLORREF) {
        let background = CreateSolidBrush(rgb(50, 59, 72));
        let mut full = RECT {
            left: x,
            top: y,
            right: x + width,
            bottom: y + 6,
        };
        FillRect(hdc, &full, background);
        DeleteObject(background as HGDIOBJ);
        if let Some(value) = used.filter(|value| (0..=100).contains(value)) {
            let foreground = CreateSolidBrush(if value >= 90 {
                rgb(255, 104, 100)
            } else {
                color
            });
            full.right = x + width * value as i32 / 100;
            FillRect(hdc, &full, foreground);
            DeleteObject(foreground as HGDIOBJ);
        }
    }

    fn remaining(reset: Option<i64>) -> String {
        let Some(reset) = reset else {
            return "—".to_string();
        };
        let seconds = reset - now();
        if seconds <= 0 {
            return "更新待ち".to_string();
        }
        let minutes = (seconds + 59) / 60;
        if minutes >= 24 * 60 {
            return format!("{}日{}h", minutes / (24 * 60), (minutes / 60) % 24);
        }
        if minutes >= 60 {
            return format!("{}h{:02}m", minutes / 60, minutes % 60);
        }
        format!("{}分", minutes)
    }

    fn used(value: Option<i64>) -> String {
        value
            .map(|number| format!("{number}%"))
            .unwrap_or_else(|| "—".to_string())
    }

    unsafe fn paint(hwnd: HWND) {
        let mut ps = PAINTSTRUCT::default();
        let target = BeginPaint(hwnd, &mut ps);
        let mut client = RECT::default();
        GetClientRect(hwnd, &mut client);
        let theme = Appearance::from_json(&crate::engine::read("widget.json"));
        let w = client.right;
        let h = client.bottom;
        if w <= 0 || h <= 0 || w > 8192 || h > 8192 || target.is_null() {
            EndPaint(hwnd, &ps);
            return;
        }
        let mut bi = BITMAPINFO::default();
        bi.bmiHeader.biSize = std::mem::size_of_val(&bi.bmiHeader) as u32;
        bi.bmiHeader.biWidth = w;
        bi.bmiHeader.biHeight = -h;
        bi.bmiHeader.biPlanes = 1;
        bi.bmiHeader.biBitCount = 32;
        bi.bmiHeader.biCompression = BI_RGB;
        let mut bits = std::ptr::null_mut();
        let layered = bare(hwnd);
        let hdc = if layered {
            CreateCompatibleDC(target)
        } else {
            target
        };
        if hdc.is_null() {
            EndPaint(hwnd, &ps);
            return;
        }
        let bitmap = if layered {
            CreateDIBSection(
                target,
                &bi,
                DIB_RGB_COLORS,
                &mut bits,
                std::ptr::null_mut(),
                0,
            )
        } else {
            std::ptr::null_mut()
        };
        let prev = if layered {
            if bitmap.is_null() || bits.is_null() {
                DeleteDC(hdc);
                EndPaint(hwnd, &ps);
                return;
            }
            SelectObject(hdc, bitmap)
        } else {
            std::ptr::null_mut()
        };
        // Draw against a stable logical canvas and let GDI map it to the current
        // window size. This keeps the six-row layout and footer together while
        // allowing the user to resize the widget freely.
        SetMapMode(hdc, MM_ANISOTROPIC);
        SetWindowExtEx(hdc, BASE_WIDTH, BASE_HEIGHT, std::ptr::null_mut());
        SetViewportExtEx(hdc, w, h, std::ptr::null_mut());
        client.right = BASE_WIDTH;
        client.bottom = BASE_HEIGHT;
        let [r, g, b] = theme.rgb;
        let background = CreateSolidBrush(if layered { 0 } else { rgb(r, g, b) });
        FillRect(hdc, &client, background);
        DeleteObject(background as HGDIOBJ);

        windows_sys::Win32::UI::WindowsAndMessaging::DrawIconEx(
            hdc,
            20,
            18,
            LoadIconW(GetModuleHandleW(std::ptr::null()), 101usize as *const u16),
            32,
            32,
            0,
            std::ptr::null_mut(),
            3,
        );
        let title_rect = RECT {
            left: 60,
            top: 16,
            right: client.right - 22,
            bottom: 53,
        };
        draw_text(
            hdc,
            if crate::DEMO.load(std::sync::atomic::Ordering::Relaxed) {
                "Usage Monitor    /    DEMO"
            } else {
                "Usage Monitor"
            },
            &mut title_rect.clone(),
            23,
            rgb(240, 245, 252),
            true,
        );
        let mut subtitle = RECT {
            left: 24,
            top: 49,
            right: client.right - 22,
            bottom: 72,
        };
        draw_text(
            hdc,
            "アカウント",
            &mut subtitle,
            12,
            rgb(153, 170, 190),
            false,
        );

        for (left, label) in [
            (224, "5時間  /  リセットまで"),
            (416, "週間  /  リセットまで"),
        ] {
            let mut rect = RECT {
                left,
                top: 49,
                right: left + 190,
                bottom: 72,
            };
            draw_text(hdc, label, &mut rect, 13, rgb(153, 170, 190), true);
        }
        let app = state().lock().ok();
        let rows = app.as_ref().map(|app| app.rows.clone()).unwrap_or_default();
        let page = app.as_ref().map(|app| app.page).unwrap_or(0);
        let start = page.saturating_mul(6);
        let visible = rows.iter().skip(start).take(6);
        if rows.is_empty() {
            let mut rect = RECT {
                left: 24,
                top: 99,
                right: client.right - 20,
                bottom: 140,
            };
            draw_text(
                hdc,
                if crate::config().is_none() {
                    "accounts.json の設定を確認してください"
                } else {
                    "右クリックで最初のアカウントを追加"
                },
                &mut rect,
                17,
                rgb(185, 214, 240),
                true,
            );
        }
        let mut y = 86;
        for row in visible {
            let color = match row.provider.to_ascii_lowercase().as_str() {
                "codex" => rgb(114, 204, 255),
                "claude" => rgb(255, 176, 132),
                "antigravity" | "agy" => rgb(124, 225, 191),
                _ => rgb(190, 188, 255),
            };
            let mut name = RECT {
                left: 24,
                top: y,
                right: 208,
                bottom: y + 24,
            };
            draw_text(hdc, &row.name, &mut name, 15, color, true);
            let mut source_rect = RECT {
                left: 24,
                top: y + 22,
                right: 208,
                bottom: y + 42,
            };
            let hint = match row.source.as_str() {
                "login" => "未接続 · 右クリックで認証".to_owned(),
                "error" => "取得できません".into(),
                "import_wait" => "JSON 待ち".into(),
                _ if row.at > 0 => format!("{}分前  更新", (now() - row.at).max(0) / 60),
                _ => "確認中".into(),
            };
            let source_label = hint.as_str();
            draw_text(
                hdc,
                source_label,
                &mut source_rect,
                12,
                rgb(143, 157, 174),
                false,
            );
            let mut five = RECT {
                left: 224,
                top: y,
                right: 292,
                bottom: y + 22,
            };
            draw_text(
                hdc,
                &used(row.five_hour.used),
                &mut five,
                15,
                rgb(238, 243, 250),
                true,
            );
            let mut five_reset = RECT {
                left: 298,
                top: y + 1,
                right: 391,
                bottom: y + 22,
            };
            draw_text(
                hdc,
                &remaining(row.five_hour.reset),
                &mut five_reset,
                13,
                rgb(153, 170, 190),
                false,
            );
            bar(hdc, 224, y + 28, 167, row.five_hour.used, color);
            let mut week = RECT {
                left: 416,
                top: y,
                right: 484,
                bottom: y + 22,
            };
            draw_text(
                hdc,
                &used(row.seven_day.used),
                &mut week,
                15,
                rgb(238, 243, 250),
                true,
            );
            let mut week_reset = RECT {
                left: 490,
                top: y + 1,
                right: client.right - 24,
                bottom: y + 22,
            };
            draw_text(
                hdc,
                &remaining(row.seven_day.reset),
                &mut week_reset,
                13,
                rgb(153, 170, 190),
                false,
            );
            bar(
                hdc,
                416,
                y + 28,
                (client.right - 24 - 416).max(80),
                row.seven_day.used,
                color,
            );
            y += 51;
        }
        let total_pages = (rows.len() + 5) / 6;
        let mut footer = RECT {
            left: 24,
            top: client.bottom - 32,
            right: client.right - 24,
            bottom: client.bottom - 10,
        };
        let footer_text = if total_pages > 1 {
            format!(
                "{} / {} ページ · 右クリックで更新・設定・ログイン",
                page + 1,
                total_pages
            )
        } else {
            "右クリックで更新・設定・アカウント追加".to_string()
        };
        draw_text(
            hdc,
            &footer_text,
            &mut footer,
            10,
            rgb(126, 141, 160),
            false,
        );
        drop(app);
        if layered {
            GdiFlush();
            // Top-down 32-bit DIB, exactly width * 4 bytes per row.
            let pixels = std::slice::from_raw_parts_mut(bits.cast::<u8>(), (w * h * 4) as usize);
            theme.composite(pixels, w as usize, h as usize);
            // UpdateLayeredWindow consumes the DIB at physical pixel dimensions.
            // Restore the identity mapping after the logical layout has been drawn.
            SetMapMode(hdc, windows_sys::Win32::Graphics::Gdi::MM_TEXT);
            let blend = BLENDFUNCTION {
                BlendOp: AC_SRC_OVER as u8,
                BlendFlags: 0,
                SourceConstantAlpha: 255,
                AlphaFormat: AC_SRC_ALPHA as u8,
            };
            UpdateLayeredWindow(
                hwnd,
                std::ptr::null_mut(),
                std::ptr::null(),
                &SIZE { cx: w, cy: h },
                hdc,
                &POINT::default(),
                0,
                &blend,
                ULW_ALPHA,
            );
            SelectObject(hdc, prev);
            DeleteObject(bitmap);
            DeleteDC(hdc);
        }
        EndPaint(hwnd, &ps);
    }

    unsafe fn tray_add(hwnd: HWND) {
        let mut data = NOTIFYICONDATAW::default();
        data.cbSize = std::mem::size_of::<NOTIFYICONDATAW>() as u32;
        data.hWnd = hwnd;
        data.uID = TRAY_ID;
        data.uFlags = NIF_MESSAGE | NIF_ICON | NIF_TIP;
        data.uCallbackMessage = TRAY_MESSAGE;
        data.hIcon = LoadIconW(GetModuleHandleW(std::ptr::null()), 101usize as *const u16);
        let tip = wide(TITLE);
        data.szTip[..tip.len().min(127)].copy_from_slice(&tip[..tip.len().min(127)]);
        Shell_NotifyIconW(NIM_ADD, &data);
    }

    unsafe fn tray_delete(hwnd: HWND) {
        let mut data = NOTIFYICONDATAW::default();
        data.cbSize = std::mem::size_of::<NOTIFYICONDATAW>() as u32;
        data.hWnd = hwnd;
        data.uID = TRAY_ID;
        Shell_NotifyIconW(NIM_DELETE, &data);
    }

    unsafe fn menu(hwnd: HWND) {
        let popup = CreatePopupMenu();
        if popup.is_null() {
            return;
        }
        let add = |id: u32, label: &str| {
            let label = wide(label);
            AppendMenuW(popup, MF_STRING, id as usize, label.as_ptr());
        };
        let theme = Appearance::from_json(&crate::engine::read("widget.json"));
        let sub = |title: &str, base: usize, choices: &[&str], selected: usize| {
            let child = CreatePopupMenu();
            for (i, label) in choices.iter().enumerate() {
                AppendMenuW(
                    child,
                    MF_STRING | if selected == i { MF_CHECKED } else { 0 },
                    base + i,
                    wide(label).as_ptr(),
                );
            }
            AppendMenuW(popup, MF_POPUP, child as usize, wide(title).as_ptr());
        };
        sub(
            "背景色",
            4010,
            &["ミッドナイト", "ネイビー", "フォレスト", "プラム"],
            COLORS.iter().position(|c| *c == theme.rgb).unwrap_or(99),
        );
        sub(
            "背景の不透明度",
            4020,
            &["100%", "92%", "80%", "60%", "35%", "0%（透明）"],
            OPACITY
                .iter()
                .position(|v| *v == theme.opacity)
                .unwrap_or(99),
        );
        sub(
            "角丸",
            4030,
            &["なし", "小", "中", "大"],
            RADII.iter().position(|v| *v == theme.radius).unwrap_or(99),
        );
        add(CMD_RESET_SIZE, "サイズを標準に戻す");
        sub(
            "サイズ",
            CMD_SIZE_SMALL as usize,
            &["小 480 × 370", "標準 634 × 490", "大 820 × 634"],
            [(480, 370), (BASE_WIDTH, BASE_HEIGHT), (820, 634)]
                .iter()
                .position(|(width, height)| window_size(hwnd) == Some((*width, *height)))
                .unwrap_or(99),
        );
        add(CMD_REFRESH, "今すぐ更新");
        add(CMD_SETTINGS, "設定ファイルを開く");
        add(
            CMD_HIDE,
            if visible(hwnd) {
                "ウィジェットを隠す"
            } else {
                "ウィジェットを表示"
            },
        );
        for (id, label, on) in [
            (CMD_FRAME, "ウィジェットモード（枠なし）", bare(hwnd)),
            (CMD_TOP, "常に最前面", top(hwnd)),
            (
                CMD_SWITCHER,
                "Alt+Tab とタスクバーに表示",
                in_switcher(hwnd),
            ),
        ] {
            AppendMenuW(
                popup,
                MF_STRING | if on { MF_CHECKED } else { 0 },
                id as usize,
                wide(label).as_ptr(),
            );
        }
        if let Ok(app) = state().lock() {
            let pages = (app.rows.len() + 5) / 6;
            if pages > 1 {
                add(CMD_PREVIOUS, "前のページ");
                add(CMD_NEXT, "次のページ");
            }
            let _ = AppendMenuW(popup, MF_SEPARATOR, 0, std::ptr::null());
            for (index, row) in app
                .rows
                .iter()
                .skip(app.page.saturating_mul(6))
                .take(6)
                .enumerate()
            {
                if row.provider == "agy" {
                    continue;
                }
                if row.provider == "codex" {
                    add(
                        CMD_LOGIN_BASE + index as u32,
                        &format!("{} · デバイスコード認証", row.name),
                    );
                    add(
                        CMD_LOGIN_BASE + 6 + index as u32,
                        &format!("{} · ブラウザ認証（予備）", row.name),
                    );
                } else {
                    add(
                        CMD_LOGIN_BASE + index as u32,
                        &format!("{} の認証を開く", row.name),
                    );
                }
            }
        }
        let _ = AppendMenuW(popup, MF_SEPARATOR, 0, std::ptr::null());
        add(CMD_ADD_CODEX, "Codexアカウントを追加");
        add(CMD_ADD_CLAUDE, "Claudeアカウントを追加");
        add(CMD_ADD_ANTIGRAVITY, "Antigravity を追加（JSON 取込）");
        let _ = AppendMenuW(popup, MF_SEPARATOR, 0, std::ptr::null());
        add(CMD_EXIT, "終了");
        let mut point = POINT::default();
        GetCursorPos(&mut point);
        SetForegroundWindow(hwnd);
        let command = TrackPopupMenu(
            popup,
            TPM_RETURNCMD | TPM_NONOTIFY | TPM_RIGHTBUTTON,
            point.x,
            point.y,
            0,
            hwnd,
            std::ptr::null(),
        );
        DestroyMenu(popup);
        if command != 0 {
            handle_command(hwnd, command as u32);
        }
    }

    unsafe fn handle_command(hwnd: HWND, command: u32) {
        match command {
            4010..=4013 | 4020..=4025 | 4030..=4033 => {
                let mut prefs = crate::engine::read("widget.json");
                let mut theme = Appearance::from_json(&prefs);
                let index = (command % 10) as usize;
                match command / 10 {
                    401 => theme.rgb = COLORS[index],
                    402 => theme.opacity = OPACITY[index],
                    _ => theme.radius = RADII[index],
                }
                theme.write(&mut prefs);
                let _ = crate::engine::save("widget.json", &prefs);
                apply(hwnd, top(hwnd), true);
                remember(hwnd);
            }
            CMD_RESET_SIZE => resize_to(hwnd, BASE_WIDTH, BASE_HEIGHT),
            CMD_SIZE_SMALL => resize_to(hwnd, 480, 370),
            CMD_SIZE_STANDARD => resize_to(hwnd, BASE_WIDTH, BASE_HEIGHT),
            CMD_SIZE_LARGE => resize_to(hwnd, 820, 634),
            CMD_REFRESH => {
                crate::refresh();
                reload();
                InvalidateRect(hwnd, std::ptr::null(), 1);
            }
            CMD_SETTINGS => {
                let _ = crate::settings();
            }
            CMD_HIDE => {
                if visible(hwnd) {
                    ShowWindow(hwnd, SW_HIDE);
                    remember(hwnd);
                } else {
                    reveal(hwnd);
                }
            }
            CMD_SHOW => reveal(hwnd),
            CMD_SWITCHER => toggle_switcher(hwnd),
            CMD_TOP | CMD_FRAME => {
                apply(
                    hwnd,
                    top(hwnd) ^ (command == CMD_TOP),
                    bare(hwnd) ^ (command == CMD_FRAME),
                );
                remember(hwnd);
            }
            CMD_EXIT => {
                DestroyWindow(hwnd);
            }
            CMD_PREVIOUS => {
                if let Ok(mut app) = state().lock() {
                    app.page = app.page.saturating_sub(1);
                }
                InvalidateRect(hwnd, std::ptr::null(), 1);
            }
            CMD_NEXT => {
                if let Ok(mut app) = state().lock() {
                    let pages = (app.rows.len() + 5) / 6;
                    if pages > 0 {
                        app.page = (app.page + 1).min(pages - 1);
                    }
                }
                InvalidateRect(hwnd, std::ptr::null(), 1);
            }
            CMD_ADD_CODEX => {
                let _ = crate::add("codex");
            }
            CMD_ADD_CLAUDE => {
                let _ = crate::add("claude");
            }
            CMD_ADD_ANTIGRAVITY => {
                let _ = crate::add("agy");
            }
            command if command >= CMD_LOGIN_BASE && command < CMD_LOGIN_BASE + 12 => {
                if let Ok(app) = state().lock() {
                    if let Some(row) = app
                        .rows
                        .get(app.page.saturating_mul(6) + ((command - CMD_LOGIN_BASE) % 6) as usize)
                    {
                        let _ = crate::login(
                            &row.id,
                            row.provider == "codex" && command < CMD_LOGIN_BASE + 6,
                        );
                    }
                }
            }
            _ => {}
        }
    }

    unsafe fn resize_hit_test(hwnd: HWND, lparam: LPARAM) -> Option<isize> {
        let x = ((lparam as i64 & 0xffff) as u16 as i16) as i32;
        let y = (((lparam as i64 >> 16) & 0xffff) as u16 as i16) as i32;
        let mut rect = RECT::default();
        if GetWindowRect(hwnd, &mut rect) == 0 {
            return None;
        }
        // Keep the resize target large enough to use on high-DPI displays.
        let edge = 8;
        let left = x < rect.left + edge;
        let right = x >= rect.right - edge;
        let top_edge = y < rect.top + edge;
        let bottom = y >= rect.bottom - edge;
        let hit = match (left, right, top_edge, bottom) {
            (true, false, true, false) => HTTOPLEFT,
            (false, true, true, false) => HTTOPRIGHT,
            (true, false, false, true) => HTBOTTOMLEFT,
            (false, true, false, true) => HTBOTTOMRIGHT,
            (true, false, false, false) => HTLEFT,
            (false, true, false, false) => HTRIGHT,
            (false, false, true, false) => HTTOP,
            (false, false, false, true) => HTBOTTOM,
            _ => return None,
        };
        Some(hit as isize)
    }

    unsafe extern "system" fn wnd_proc(
        hwnd: HWND,
        message: u32,
        wparam: WPARAM,
        lparam: LPARAM,
    ) -> isize {
        match message {
            WM_NCCREATE => DefWindowProcW(hwnd, message, wparam, lparam),
            WM_NCCALCSIZE if bare(hwnd) => 0,
            WM_GETMINMAXINFO => {
                let info = &mut *(lparam as *mut MINMAXINFO);
                info.ptMinTrackSize.x = MIN_WIDTH;
                info.ptMinTrackSize.y = MIN_HEIGHT;
                info.ptMaxTrackSize.x = MAX_WIDTH;
                info.ptMaxTrackSize.y = MAX_HEIGHT;
                0
            }
            WM_NCHITTEST => resize_hit_test(hwnd, lparam).unwrap_or_else(|| {
                if bare(hwnd) {
                    HTCLIENT as isize
                } else {
                    DefWindowProcW(hwnd, message, wparam, lparam)
                }
            }),
            WM_PAINT => {
                paint(hwnd);
                0
            }
            WM_TIMER => {
                if visible(hwnd) {
                    reload();
                    InvalidateRect(hwnd, std::ptr::null(), 1);
                }
                0
            }
            WM_EXITSIZEMOVE => {
                remember(hwnd);
                InvalidateRect(hwnd, std::ptr::null(), 1);
                0
            }
            WM_COMMAND => {
                handle_command(hwnd, wparam as u32 & 0xffff);
                0
            }
            WM_RBUTTONUP => {
                menu(hwnd);
                0
            }
            WM_LBUTTONDOWN if bare(hwnd) => {
                SendMessageW(hwnd, WM_NCLBUTTONDOWN, HTCAPTION as usize, 0);
                0
            }
            WM_CLOSE => {
                ShowWindow(hwnd, SW_HIDE);
                remember(hwnd);
                0
            }
            WM_DESTROY => {
                tray_delete(hwnd);
                PostQuitMessage(0);
                0
            }
            TRAY_MESSAGE => {
                if lparam as u32 == WM_LBUTTONDBLCLK {
                    reveal(hwnd);
                } else if lparam as u32 == WM_RBUTTONUP {
                    menu(hwnd);
                }
                0
            }
            _ => DefWindowProcW(hwnd, message, wparam, lparam),
        }
    }

    pub fn show() {
        reload();
        unsafe {
            let instance: HINSTANCE = GetModuleHandleW(std::ptr::null());
            let class = wide(CLASS_NAME);
            let window_title = wide(TITLE);
            let wc = WNDCLASSEXW {
                cbSize: std::mem::size_of::<WNDCLASSEXW>() as u32,
                style: windows_sys::Win32::UI::WindowsAndMessaging::CS_HREDRAW
                    | windows_sys::Win32::UI::WindowsAndMessaging::CS_VREDRAW,
                lpfnWndProc: Some(wnd_proc),
                cbClsExtra: 0,
                cbWndExtra: 0,
                hInstance: instance,
                hIcon: LoadIconW(GetModuleHandleW(std::ptr::null()), 101usize as *const u16),
                hCursor: LoadCursorW(std::ptr::null_mut(), IDC_ARROW),
                hbrBackground: std::ptr::null_mut() as HBRUSH,
                lpszMenuName: std::ptr::null(),
                lpszClassName: class.as_ptr(),
                hIconSm: LoadIconW(GetModuleHandleW(std::ptr::null()), 101usize as *const u16),
            };
            RegisterClassExW(&wc);
            let prefs = crate::engine::read("widget.json");
            let (width, height) = saved_size(&prefs);
            let hwnd = CreateWindowExW(
                switcher_style(0, prefs["show_in_alt_tab"] == true),
                class.as_ptr(),
                window_title.as_ptr(),
                WS_OVERLAPPED | WS_CAPTION | WS_SYSMENU | WS_MINIMIZEBOX,
                120,
                120,
                width,
                height,
                std::ptr::null_mut(),
                std::ptr::null_mut(),
                instance,
                std::ptr::null(),
            );
            if hwnd.is_null() {
                return;
            }
            SetTimer(hwnd, TIMER_ID, 10_000, None);
            tray_add(hwnd);

            ShowWindow(hwnd, SW_HIDE);
            if prefs["visible"] != false {
                ShowWindow(hwnd, SW_SHOW);
            }
            apply(hwnd, prefs["topmost"] == true, prefs["borderless"] != false);
            UpdateWindow(hwnd);
            let mut message = windows_sys::Win32::UI::WindowsAndMessaging::MSG::default();
            while GetMessageW(&mut message, std::ptr::null_mut(), 0, 0) > 0 {
                TranslateMessage(&message);
                DispatchMessageW(&message);
            }
        }
    }

    #[cfg(test)]
    mod tests {
        use super::*;
        use serde_json::json;

        #[test]
        fn switcher_preserves_layering_and_pinning() {
            for flags in [
                0,
                WS_EX_LAYERED,
                WS_EX_TOPMOST,
                WS_EX_LAYERED | WS_EX_TOPMOST,
            ] {
                let on = switcher_style(flags | WS_EX_TOOLWINDOW, true);
                assert_eq!(on, flags | WS_EX_APPWINDOW);
                assert_eq!(switcher_style(on, false), flags | WS_EX_TOOLWINDOW);
            }
        }

        #[test]
        fn resize_dimensions_are_clamped_to_safe_bounds() {
            assert_eq!(clamp_dimension(-1, MIN_WIDTH, MAX_WIDTH), MIN_WIDTH);
            assert_eq!(clamp_dimension(99999, MIN_WIDTH, MAX_WIDTH), MAX_WIDTH);
            assert_eq!(clamp_dimension(512, MIN_WIDTH, MAX_WIDTH), 512);
        }

        #[test]
        fn saved_size_uses_defaults_and_clamps_invalid_preferences() {
            assert_eq!(saved_size(&json!({})), (BASE_WIDTH, BASE_HEIGHT));
            assert_eq!(
                saved_size(&json!({"width": 320, "height": 99999})),
                (MIN_WIDTH, MAX_HEIGHT)
            );
            assert_eq!(
                saved_size(&json!({"width": 720, "height": 540})),
                (720, 540)
            );
        }
    }
}

#[cfg(windows)]
pub use windows_widget::show;
