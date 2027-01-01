//! Windows-only pieces of the application shell.
use std::{
    env,
    os::windows::process::CommandExt,
    path::{Path, PathBuf},
    process::Command,
};
use windows_sys::Win32::{
    Foundation::SYSTEMTIME,
    System::{
        Registry::{
            HKEY_CURRENT_USER, REG_SZ, RRF_RT_REG_BINARY, RRF_RT_REG_SZ, RegDeleteKeyValueW,
            RegGetValueW, RegSetKeyValueW,
        },
        Time::SystemTimeToTzSpecificLocalTime,
    },
    UI::WindowsAndMessaging::*,
};

const RUN: &str = r"Software\Microsoft\Windows\CurrentVersion\Run";
// Task Manager and Settings record a disabled startup entry here.
const APPROVED: &str = r"Software\Microsoft\Windows\CurrentVersion\Explorer\StartupApproved\Run";
const ENTRY: &str = "Usage Monitor";
pub const AUTOSTART_FAILED: &str = "自動起動の設定を変更できませんでした。";

fn wide(s: &str) -> Vec<u16> {
    s.encode_utf16().chain([0]).collect()
}
pub fn data_dir() -> Option<PathBuf> {
    Some(PathBuf::from(env::var_os("LOCALAPPDATA")?).join("UsageMonitorPublic"))
}
/// %LOCALAPPDATA% is already private to the user.
pub fn protect(_dir: &Path) {}
pub fn cli_candidates(name: &str) -> Option<Vec<PathBuf>> {
    let npm = PathBuf::from(env::var_os("APPDATA")?).join("npm/node_modules");
    let local = PathBuf::from(env::var_os("LOCALAPPDATA")?);
    let bin = PathBuf::from(env::var_os("USERPROFILE")?).join(".local/bin");
    Some(match name {
        "codex" => vec![
            npm.join("@openai/codex/node_modules/@openai/codex-win32-x64/vendor/x86_64-pc-windows-msvc/bin/codex.exe"),
            bin.join("codex.exe"),
        ],
        "claude" => vec![
            bin.join("claude.exe"),
            npm.join("@anthropic-ai/claude-code/bin/claude.exe"),
        ],
        "agy" => vec![local.join("agy/bin/agy.exe")],
        _ => return None,
    })
}
pub fn is_executable(path: &Path) -> bool {
    path.is_file()
        && path
            .extension()
            .is_some_and(|e| e.eq_ignore_ascii_case("exe"))
}
pub fn prepare(_cmd: &mut Command, _exe: &Path) {}
pub fn open_text(file: &str) {
    if let Some(root) = env::var_os("SystemRoot") {
        let _ = Command::new(PathBuf::from(root).join("System32/notepad.exe"))
            .arg(file)
            .spawn();
    }
}
/// Runs an interactive login in its own console and waits for it.
pub fn run_login(mut cmd: Command) -> bool {
    cmd.creation_flags(0x10).status().is_ok_and(|s| s.success())
}
pub fn message(text: &str, ok: bool) {
    let (text, title) = (wide(text), wide("Usage Monitor"));
    let icon = if ok {
        MB_ICONINFORMATION
    } else {
        MB_ICONWARNING
    };
    unsafe {
        MessageBoxW(
            std::ptr::null_mut(),
            text.as_ptr(),
            title.as_ptr(),
            MB_OK | icon,
        );
    }
}
pub fn show_running_instance() {
    let class = wide("UsageMonitorPublicWindow");
    unsafe {
        let w = FindWindowW(class.as_ptr(), std::ptr::null());
        if !w.is_null() {
            PostMessageW(w, WM_COMMAND, 1012, 0);
            SetForegroundWindow(w);
        }
    }
}
/// Local offset from UTC, in seconds, at the given moment (daylight saving included).
pub fn utc_offset(at: i64) -> i32 {
    use chrono::{DateTime, Datelike, NaiveDate, Timelike};
    let offset = || {
        let t = DateTime::from_timestamp(at, 0)?.naive_utc();
        let utc = SYSTEMTIME {
            wYear: t.year().try_into().ok()?,
            wMonth: t.month() as u16,
            wDay: t.day() as u16,
            wHour: t.hour() as u16,
            wMinute: t.minute() as u16,
            wSecond: t.second() as u16,
            ..Default::default()
        };
        let mut l = SYSTEMTIME::default();
        if unsafe { SystemTimeToTzSpecificLocalTime(std::ptr::null(), &utc, &mut l) } == 0 {
            return None;
        }
        let local = NaiveDate::from_ymd_opt(l.wYear as i32, l.wMonth as u32, l.wDay as u32)?
            .and_hms_opt(l.wHour as u32, l.wMinute as u32, l.wSecond as u32)?;
        i32::try_from((local - t).num_seconds()).ok()
    };
    offset().unwrap_or(0)
}

fn registered() -> Option<String> {
    let (key, name) = (wide(RUN), wide(ENTRY));
    let mut buf = [0u16; 2048];
    let mut size = std::mem::size_of_val(&buf) as u32;
    let status = unsafe {
        RegGetValueW(
            HKEY_CURRENT_USER,
            key.as_ptr(),
            name.as_ptr(),
            RRF_RT_REG_SZ,
            std::ptr::null_mut(),
            buf.as_mut_ptr().cast(),
            &mut size,
        )
    };
    let len = (size as usize / 2).saturating_sub(1);
    (status == 0).then(|| String::from_utf16_lossy(&buf[..len]))
}
fn disabled_by_user() -> bool {
    let (key, name) = (wide(APPROVED), wide(ENTRY));
    let mut buf = [0u8; 64];
    let mut size = buf.len() as u32;
    let status = unsafe {
        RegGetValueW(
            HKEY_CURRENT_USER,
            key.as_ptr(),
            name.as_ptr(),
            RRF_RT_REG_BINARY,
            std::ptr::null_mut(),
            buf.as_mut_ptr().cast(),
            &mut size,
        )
    };
    status == 0 && size > 0 && buf[0] & 1 == 1
}
fn command() -> Option<String> {
    Some(format!("\"{}\"", env::current_exe().ok()?.to_str()?))
}
pub fn autostart() -> bool {
    registered().is_some_and(|v| command().is_some_and(|c| v.eq_ignore_ascii_case(&c)))
        && !disabled_by_user()
}
pub fn set_autostart(on: bool) -> bool {
    let (key, name, approved) = (wide(RUN), wide(ENTRY), wide(APPROVED));
    unsafe {
        if !on {
            return RegDeleteKeyValueW(HKEY_CURRENT_USER, key.as_ptr(), name.as_ptr()) == 0;
        }
        let Some(value) = command().map(|c| wide(&c)) else {
            return false;
        };
        // Turning it on here also lifts an earlier "disabled" mark for this entry.
        RegDeleteKeyValueW(HKEY_CURRENT_USER, approved.as_ptr(), name.as_ptr());
        RegSetKeyValueW(
            HKEY_CURRENT_USER,
            key.as_ptr(),
            name.as_ptr(),
            REG_SZ,
            value.as_ptr().cast(),
            (value.len() * 2) as u32,
        ) == 0
    }
}
/// Follows the portable executable when it was moved after being registered.
pub fn repair_autostart() {
    let moved = registered().is_some_and(|v| !PathBuf::from(v.trim_matches('"')).is_file());
    if moved && !disabled_by_user() {
        set_autostart(true);
    }
}
