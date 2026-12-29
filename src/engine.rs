#[path = "claude_cli.rs"]
pub mod claude_cli;
use serde_json::{Value as V, json};
use std::{
    env, fs,
    io::{self, Read},
    path::PathBuf,
    process::{Command, Stdio},
    thread,
    time::{Duration, SystemTime, UNIX_EPOCH},
};
pub fn now() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap()
        .as_secs() as i64
}
pub fn read(file: &str) -> V {
    fs::read(file)
        .ok()
        .and_then(|s| serde_json::from_slice(&s).ok())
        .unwrap_or_default()
}
pub fn save(file: &str, v: &V) -> io::Result<()> {
    let tmp = format!("{file}.{}.tmp", std::process::id());
    fs::write(&tmp, v.to_string())?;
    fs::rename(tmp, file)
}
pub fn run(path: PathBuf, args: &[&str], seconds: u64) -> Option<String> {
    run_profile(path, args, seconds, None)
}
pub fn profile_dir(name: &str) -> Option<PathBuf> {
    let d = env::current_dir().ok()?.join("profiles").join(name);
    d.join("ready").is_file().then_some(d)
}
pub fn cli(p: &str) -> Option<PathBuf> {
    let app = PathBuf::from(env::var_os("APPDATA")?);
    let local = PathBuf::from(env::var_os("LOCALAPPDATA")?);
    let user = PathBuf::from(env::var_os("USERPROFILE")?);
    let override_path = env::var_os(format!("USAGE_MONITOR_{}_EXE", p.to_ascii_uppercase()));
    let candidates=match p{
 "codex"=>vec![app.join("npm/node_modules/@openai/codex/node_modules/@openai/codex-win32-x64/vendor/x86_64-pc-windows-msvc/bin/codex.exe"),user.join(".local/bin/codex.exe")],
 "claude"=>vec![user.join(".local/bin/claude.exe"),app.join("npm/node_modules/@anthropic-ai/claude-code/bin/claude.exe")],
 "agy"=>vec![local.join("agy/bin/agy.exe")],_=>return None};
    if let Some(o) = override_path {
        let path = PathBuf::from(o);
        return (path.is_absolute()
            && path.is_file()
            && path.extension()?.eq_ignore_ascii_case("exe"))
        .then_some(path);
    }
    candidates
        .into_iter()
        .find(|x| x.is_absolute() && x.is_file())
}
fn run_profile(
    path: PathBuf,
    args: &[&str],
    seconds: u64,
    profile: Option<&str>,
) -> Option<String> {
    let mut cmd = Command::new(&path);
    if let Some(name) = profile {
        let d = profile_dir(name)?;
        match name {
            _ if name.starts_with("claude") => {
                cmd.env("CLAUDE_CONFIG_DIR", d)
                    .env_remove("CLAUDE_CODE_OAUTH_TOKEN")
                    .env_remove("ANTHROPIC_AUTH_TOKEN");
            }
            _ => return None,
        }
    }
    if path.ends_with("claude.exe") {
        for k in [
            "DISABLE_TELEMETRY",
            "DISABLE_ERROR_REPORTING",
            "DISABLE_AUTOUPDATER",
            "CLAUDE_CODE_DISABLE_AUTO_MEMORY",
            "CLAUDE_CODE_DISABLE_1M_CONTEXT",
        ] {
            cmd.env(k, "1");
        }
    }
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        cmd.creation_flags(0x08000000);
    }
    let mut p = cmd
        .args(args)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
        .ok()?;
    let stdout = p.stdout.take()?;
    let reader = thread::spawn(move || {
        let mut s = String::new();
        stdout.take(1024 * 1024).read_to_string(&mut s).ok()?;
        Some(s)
    });
    for _ in 0..seconds * 10 {
        if let Ok(Some(status)) = p.try_wait() {
            return if status.success() {
                reader.join().ok()?
            } else {
                None
            };
        }
        thread::sleep(Duration::from_millis(100))
    }
    let _ = p.kill();
    let _ = p.wait();
    None
}
pub fn window(p: Option<f64>, r: Option<i64>) -> V {
    match p.filter(|x| (0.0..=100.).contains(x)) {
        Some(x) => json!({"used":x.round() as i64,"reset":r}),
        _ => V::Null,
    }
}
pub fn row(a: V, b: V, at: i64, source: &str) -> V {
    if a.is_null() && b.is_null() {
        return V::Null;
    }
    json!({"five_hour":a,"seven_day":b,"at":at,"source":source})
}
pub fn codex(profile: Option<&str>) -> Option<V> {
    let limits = crate::codex::fetch(&cli("codex")?, &profile_dir(profile?)?)?;
    let w = |key: &str, minutes: i64| {
        let v = &limits[key];
        if v["windowDurationMins"]
            .as_i64()
            .is_some_and(|n| n != minutes)
        {
            return V::Null;
        }
        window(v["usedPercent"].as_f64(), v["resetsAt"].as_i64())
    };
    let r = row(w("primary", 300), w("secondary", 10080), now(), "live");
    (!r.is_null()).then_some(r)
}
pub fn agy(j: &V) -> Option<V> {
    if j["status"] != "SUCCESS" || j["num_turns"] != 0 {
        return None;
    }
    let mut rows = json!({});
    for g in j["command"]["data"]["groups"].as_array()? {
        let id = match g["name"].as_str()?.to_lowercase().as_str() {
            "gemini models" => "gemini",
            "claude and gpt models" => "third",
            _ => continue,
        };
        let buckets = g["buckets"].as_array()?;
        let w = |k: &str| {
            let Some(v) = buckets
                .iter()
                .find(|b| b["window"] == k && b["disabled"] != true)
            else {
                return V::Null;
            };
            let r = v["reset_time"]
                .as_str()
                .and_then(|s| chrono::DateTime::parse_from_rfc3339(s).ok())
                .map(|d| d.timestamp());
            window(v["remaining_fraction"].as_f64().map(|x| 100. * (1. - x)), r)
        };
        rows[id] = row(w("5h"), w("weekly"), now(), "live");
    }
    Some(rows)
}
pub fn google() -> Option<V> {
    let path = cli("agy")?;
    let version = run(path.clone(), &["--version"], 4)?;
    let v = version
        .trim()
        .split('.')
        .map(str::parse::<u32>)
        .collect::<Result<Vec<_>, _>>()
        .ok()?;
    if v.len() != 3 || v.as_slice() < &[1, 5, 22][..] {
        return None;
    }
    let data = run(path, &["usage", "--json"], 24)?;
    agy(&serde_json::from_str(&data).ok()?)
}
