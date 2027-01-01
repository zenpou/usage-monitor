//! macOS-only pieces of the application shell.
use std::{
    env,
    ffi::OsStr,
    fs,
    os::unix::fs::PermissionsExt,
    path::{Path, PathBuf},
    process::{Command, Stdio},
    time::{Duration, Instant},
};

const AGENT: &str = "io.github.zenpou.usage-monitor";
pub const AUTOSTART_FAILED: &str = "自動起動の設定を変更できませんでした。アプリを「アプリケーション」フォルダーに移し、開き直してからお試しください。";
const LOGIN_LIMIT: Duration = Duration::from_secs(15 * 60);

fn home() -> Option<PathBuf> {
    env::var_os("HOME").map(PathBuf::from)
}
pub fn data_dir() -> Option<PathBuf> {
    Some(home()?.join("Library/Application Support/UsageMonitor"))
}
/// The data directory holds CLI logins, so other users must not read it.
pub fn protect(dir: &Path) {
    let _ = fs::set_permissions(dir, fs::Permissions::from_mode(0o700));
}
/// Where package managers and installers put commands.
fn bin_dirs() -> Vec<PathBuf> {
    let Some(home) = home() else {
        return vec![];
    };
    let mut dirs = vec![
        home.join(".local/bin"),
        "/opt/homebrew/bin".into(),
        "/usr/local/bin".into(),
        home.join(".npm-global/bin"),
        home.join(".bun/bin"),
        home.join(".volta/bin"),
    ];
    let mut nodes: Vec<PathBuf> = fs::read_dir(home.join(".nvm/versions/node"))
        .into_iter()
        .flatten()
        .flatten()
        .map(|n| n.path())
        .collect();
    nodes.sort_by_key(|p| std::cmp::Reverse(node_version(p)));
    dirs.extend(nodes.into_iter().map(|n| n.join("bin")));
    dirs
}
fn node_version(dir: &Path) -> Vec<u32> {
    let name = dir.file_name().unwrap_or_default().to_string_lossy();
    name.trim_start_matches('v')
        .split('.')
        .map(|n| n.parse().unwrap_or(0))
        .collect()
}
pub fn cli_candidates(name: &str) -> Option<Vec<PathBuf>> {
    Some(bin_dirs().into_iter().map(|d| d.join(name)).collect())
}
pub fn is_executable(path: &Path) -> bool {
    fs::metadata(path).is_ok_and(|m| m.is_file() && m.permissions().mode() & 0o111 != 0)
}
/// Apps opened from Finder get a minimal PATH; npm-installed CLIs need `node` from it.
pub fn prepare(cmd: &mut Command, exe: &Path) {
    let mut dirs: Vec<PathBuf> = exe.parent().map(PathBuf::from).into_iter().collect();
    dirs.extend(bin_dirs());
    dirs.extend(env::split_paths(
        &env::var_os("PATH").unwrap_or_else(|| "/usr/bin:/bin:/usr/sbin:/sbin".into()),
    ));
    if let Ok(path) = env::join_paths(dirs) {
        cmd.env("PATH", path);
    }
}
pub fn open_text(file: &str) {
    let _ = Command::new("/usr/bin/open").args(["-t", file]).status();
}
fn quote(s: &OsStr) -> Option<String> {
    Some(format!("'{}'", s.to_str()?.replace('\'', r"'\''")))
}
fn login_script(cmd: &Command, status: &Path) -> Option<String> {
    let mut script = String::from("#!/bin/sh\n");
    for (key, value) in cmd.get_envs() {
        let key = key.to_str()?;
        match value {
            // Keep what the user's own shell configuration added.
            Some(v) if key == "PATH" => script += &format!("export PATH={}:\"$PATH\"\n", quote(v)?),
            Some(v) => script += &format!("export {key}={}\n", quote(v)?),
            None => script += &format!("unset {key}\n"),
        }
    }
    // Closing the window or pressing Ctrl+C must still report a result.
    script += &format!(
        "rc=1\nfinish() {{ echo $rc > {}; }}\ntrap finish EXIT\ntrap 'exit 1' HUP INT TERM\n",
        quote(status.as_os_str())?
    );
    script += &quote(cmd.get_program())?;
    for arg in cmd.get_args() {
        script += &format!(" {}", quote(arg)?);
    }
    script += "\nrc=$?\n";
    Some(script)
}
/// Runs an interactive login in Terminal and waits for the exit status it records.
pub fn run_login(cmd: Command) -> bool {
    let Ok(dir) = env::current_dir() else {
        return false;
    };
    let (file, status) = (dir.join("login.command"), dir.join("login.status"));
    let _ = fs::remove_file(&status);
    let Some(script) = login_script(&cmd, &status) else {
        return false;
    };
    let opened = fs::write(&file, script).is_ok()
        && fs::set_permissions(&file, fs::Permissions::from_mode(0o700)).is_ok()
        && Command::new("/usr/bin/open")
            .args(["-a", "Terminal"])
            .arg(&file)
            .status()
            .is_ok_and(|s| s.success());
    let started = Instant::now();
    let mut ok = false;
    while opened && started.elapsed() < LOGIN_LIMIT {
        if let Ok(code) = fs::read_to_string(&status)
            && code.ends_with('\n')
        {
            ok = code.trim() == "0";
            break;
        }
        std::thread::sleep(Duration::from_millis(500));
    }
    let _ = fs::remove_file(&file);
    let _ = fs::remove_file(&status);
    ok
}
/// Shown by a helper process because callers are not on the main thread.
pub fn message(text: &str, ok: bool) {
    let icon = if ok { "note" } else { "caution" };
    let script = format!(
        "on run argv\ndisplay dialog (item 1 of argv) with title \"Usage Monitor\" buttons {{\"OK\"}} default button 1 with icon {icon}\nend run"
    );
    let child = Command::new("/usr/bin/osascript")
        .args(["-e", &script, text])
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn();
    if let Ok(mut child) = child {
        std::thread::spawn(move || child.wait());
    }
}
/// Opening the app bundle again is delivered to the running instance by macOS.
pub fn show_running_instance() {}

pub fn utc_offset(at: i64) -> i32 {
    use objc2_foundation::{NSDate, NSTimeZone};
    let date = NSDate::dateWithTimeIntervalSince1970(at as f64);
    NSTimeZone::localTimeZone().secondsFromGMTForDate(&date) as i32
}

fn agent_file() -> Option<PathBuf> {
    Some(home()?.join(format!("Library/LaunchAgents/{AGENT}.plist")))
}
fn agent(exe: &str) -> String {
    let exe = exe
        .replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;");
    format!(
        r#"<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
<plist version="1.0">
<dict>
  <key>Label</key><string>{AGENT}</string>
  <key>ProgramArguments</key><array><string>{exe}</string></array>
  <key>RunAtLoad</key><true/>
  <key>ProcessType</key><string>Interactive</string>
</dict>
</plist>
"#
    )
}
fn current_agent() -> Option<String> {
    let exe = env::current_exe().ok()?;
    let exe = exe.to_str()?;
    // A quarantined app runs from a random, temporary path until it is moved.
    (!exe.contains("/AppTranslocation/")).then(|| agent(exe))
}
pub fn autostart() -> bool {
    let saved = agent_file().and_then(|f| fs::read_to_string(f).ok());
    match current_agent() {
        Some(agent) => saved == Some(agent),
        // Not installed yet: an entry that exists can at least be turned off.
        None => saved.is_some(),
    }
}
pub fn set_autostart(on: bool) -> bool {
    let Some(file) = agent_file() else {
        return false;
    };
    if !on {
        return fs::remove_file(file).is_ok();
    }
    let Some(text) = current_agent() else {
        return false;
    };
    file.parent().is_some_and(|d| fs::create_dir_all(d).is_ok()) && fs::write(file, text).is_ok()
}
/// Follows the app when it was moved after being registered.
pub fn repair_autostart() {
    let Some(saved) = agent_file().and_then(|f| fs::read_to_string(f).ok()) else {
        return;
    };
    let exe = saved
        .split_once("<array><string>")
        .and_then(|(_, rest)| rest.split_once("</string>"))
        .map(|(exe, _)| {
            exe.replace("&lt;", "<")
                .replace("&gt;", ">")
                .replace("&amp;", "&")
        });
    if exe.is_some_and(|e| !Path::new(&e).is_file()) {
        set_autostart(true);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn login_script_quotes_values_and_clears_keys() {
        let mut cmd = Command::new("/opt/it's here/codex");
        cmd.env_remove("OPENAI_API_KEY")
            .env("CODEX_HOME", "/Users/me/Application Support/$(x)")
            .arg("login");
        let s = login_script(&cmd, Path::new("/tmp/a b")).unwrap();
        assert!(s.contains("unset OPENAI_API_KEY\n"));
        assert!(s.contains("export CODEX_HOME='/Users/me/Application Support/$(x)'\n"));
        assert!(s.contains("finish() { echo $rc > '/tmp/a b'; }\ntrap finish EXIT\n"));
        assert!(s.ends_with("'/opt/it'\\''s here/codex' 'login'\nrc=$?\n"));
    }

    /// Runs the generated script for real, including an interruption.
    #[test]
    fn login_script_always_reports() {
        let dir = env::temp_dir().join(format!("um-login-{}", std::process::id()));
        fs::create_dir_all(&dir).unwrap();
        for (body, expected) in [
            ("exit 0", "0\n"),
            ("exit 3", "3\n"),
            ("kill -HUP $PPID", "1\n"),
        ] {
            let status = dir.join("status");
            let mut cmd = Command::new("/bin/sh");
            cmd.args(["-c", body]);
            let script = login_script(&cmd, &status).unwrap();
            let file = dir.join("script");
            fs::write(&file, script).unwrap();
            let _ = Command::new("/bin/sh").arg(&file).status().unwrap();
            assert_eq!(fs::read_to_string(&status).unwrap(), expected, "{body}");
            fs::remove_file(&status).unwrap();
        }
        fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn newest_node_comes_first() {
        let v = |s: &str| node_version(Path::new(s));
        assert!(v("/n/v22.3.0") > v("/n/v9.11.2"));
    }

    #[test]
    fn agent_escapes_the_path() {
        assert!(agent("/A & B/x").contains("<array><string>/A &amp; B/x</string></array>"));
    }
}
