#![windows_subsystem = "windows"]
#[cfg_attr(not(windows), allow(dead_code))]
mod appearance;
mod chart;
#[cfg_attr(windows, path = "chart_window_windows.rs")]
#[cfg_attr(target_os = "macos", path = "chart_window_macos.rs")]
mod chart_window;
mod codex;
mod engine;
mod history;
#[cfg_attr(windows, path = "platform_windows.rs")]
#[cfg_attr(target_os = "macos", path = "platform_macos.rs")]
mod platform;
mod view;
#[cfg_attr(windows, path = "widget_windows.rs")]
#[cfg_attr(target_os = "macos", path = "widget_macos.rs")]
mod widget;
use engine::{now, profile_dir, read, save};
use serde_json::{Value as V, json};
use std::{
    env, fs,
    io::{Read, Write},
    path::PathBuf,
    process::Command,
    sync::{
        Mutex,
        atomic::{AtomicBool, Ordering},
    },
    thread,
    time::Duration,
};
static DEMO: AtomicBool = AtomicBool::new(false);
static REFRESH: AtomicBool = AtomicBool::new(false);
static EDIT: Mutex<()> = Mutex::new(());
static LOGIN: AtomicBool = AtomicBool::new(false);
const CONFIG: &str = "accounts.json";
fn defaults() -> V {
    json!({"interval_seconds":300,"api":false,"accounts":[]})
}
fn save_config(c: &V) -> std::io::Result<()> {
    fs::write("accounts.new", serde_json::to_vec_pretty(c)?)?;
    fs::rename("accounts.new", CONFIG)
}
fn provider(id: &str) -> Option<&'static str> {
    ["codex", "claude", "agy"].into_iter().find(|p| {
        id.strip_prefix(p).is_some_and(|s| {
            s.is_empty() || s.parse::<u32>().is_ok_and(|n| n >= 2 && s == n.to_string())
        })
    })
}
fn config() -> Option<V> {
    let c = read(CONFIG);
    let mut ids = std::collections::HashSet::new();
    for a in c["accounts"].as_array()? {
        let id = a["id"].as_str()?;
        provider(id)?;
        if !ids.insert(id) || a["name"].as_str()?.trim().is_empty() {
            return None;
        }
    }
    Some(c)
}
fn snapshot() -> V {
    let mut rows = read("usage.json");
    if !rows.is_array() {
        return json!([]);
    }
    for row in rows.as_array_mut().unwrap() {
        for k in ["five_hour", "seven_day"] {
            if row[k]["reset"].as_i64().is_some_and(|t| t <= now()) {
                row[k] = V::Null;
            }
        }
    }
    rows
}
fn refresh() {
    REFRESH.store(true, Ordering::Release)
}
fn settings() {
    if DEMO.load(Ordering::Relaxed) {
        return;
    }
    platform::open_text(CONFIG);
}
fn toggle_autostart() {
    if DEMO.load(Ordering::Relaxed) {
        return;
    }
    if !platform::set_autostart(!platform::autostart()) {
        platform::message(platform::AUTOSTART_FAILED, false);
    }
}
fn add(p: &str) {
    if DEMO.load(Ordering::Relaxed) {
        return;
    }
    if provider(p) != Some(p) {
        return;
    }
    let _lock = EDIT.lock().unwrap();
    let Some(mut c) = config() else { return };
    let rows = c["accounts"].as_array_mut().unwrap();
    let mut n = 2u32;
    let first = !rows.iter().any(|v| v["id"] == p) && !PathBuf::from("profiles").join(p).exists();
    while rows.iter().any(|v| v["id"] == format!("{p}{n}"))
        || profile_dir(&format!("{p}{n}")).is_some()
    {
        n += 1
    }
    let id = if first {
        p.to_string()
    } else {
        format!("{p}{n}")
    };
    let label = match p {
        "agy" => "AG",
        "claude" => "Claude",
        _ => "Codex",
    };
    rows.push(json!({"id":id,"name":format!("{label} {}",if first{1}else{n})}));
    if save_config(&c).is_ok() {
        refresh();
        settings()
    }
}
fn login_result(ok: bool, device: bool, id: &str) {
    let info = if ok {
        "公式CLIの認証が完了しました。利用枠を再取得します。"
    } else if device {
        "デバイス認証が完了しませんでした。ChatGPTの設定で利用できるか確認するか、右クリックでブラウザ認証を選んでください。"
    } else {
        "ログインが完了しませんでした。認証画面を閉じた場合は再度お試しください。"
    };
    platform::message(&format!("{id}\n{info}"), ok);
}
fn login(id: &str, device: bool) {
    if DEMO.load(Ordering::Relaxed) {
        return;
    }
    let Some(p) = provider(id) else { return };
    if p == "agy" {
        settings();
        return;
    }
    if LOGIN.swap(true, Ordering::SeqCst) {
        return;
    }
    let id = id.to_owned();
    thread::spawn(move || {
        let dir = env::current_dir().unwrap().join("profiles").join(&id);
        let exe = if p == "claude" {
            engine::claude_cli::find().ok().map(|(exe, _)| exe)
        } else {
            engine::cli(p)
        };
        let Some(exe) = exe else {
            LOGIN.store(false, Ordering::SeqCst);
            platform::message(
                &format!(
                    "{id}\n対応する公式CLIが見つかりません。インストールまたは更新してから、もう一度お試しください。"
                ),
                false,
            );
            return;
        };
        let (key, args) = if p == "codex" {
            (
                "CODEX_HOME",
                if device {
                    vec!["login", "--device-auth"]
                } else {
                    vec!["login"]
                },
            )
        } else {
            ("CLAUDE_CONFIG_DIR", vec!["auth", "login"])
        };
        let mut cmd = Command::new(&exe);
        platform::prepare(&mut cmd, &exe);
        for k in [
            "ANTHROPIC_API_KEY",
            "ANTHROPIC_BASE_URL",
            "ANTHROPIC_AUTH_TOKEN",
            "CLAUDE_CODE_OAUTH_TOKEN",
            "OPENAI_API_KEY",
            "CODEX_API_KEY",
            "CODEX_ACCESS_TOKEN",
        ] {
            cmd.env_remove(k);
        }
        cmd.env(key, &dir).args(args);
        let ok = fs::create_dir_all(&dir).is_ok()
            && platform::run_login(cmd)
            && fs::write(dir.join("ready"), []).is_ok();
        LOGIN.store(false, Ordering::SeqCst);
        refresh();
        login_result(ok, device, &id);
    });
}
fn collect(a: &V) -> Vec<V> {
    let id = a["id"].as_str().unwrap();
    let p = provider(id).unwrap();
    let profile = (p != "agy" || id != p).then_some(id);
    let name = a["name"].as_str().unwrap();
    let pending = profile.is_some() && profile_dir(id).is_none();
    let mut failure = "error";
    let values = match p {
        "agy" if profile.is_none() => engine::google(),
        "agy" => {
            let path = format!("imports/{id}.json");
            let input = read(&path);
            let at = input["at"].as_i64().unwrap_or(0);
            if at >= now() - 3600 && at <= now() {
                let mut out = json!({});
                for group in ["gemini", "third"] {
                    let w = |k: &str| {
                        engine::window(
                            input[group][k]["used"].as_f64(),
                            input[group][k]["reset"].as_i64(),
                        )
                    };
                    out[group] = engine::row(w("five_hour"), w("seven_day"), at, "import");
                }
                Some(out)
            } else {
                None
            }
        }
        _ if pending => None,
        "codex" => engine::codex(profile),
        _ => engine::claude_cli::fetch_profile(profile, a["plan"].as_str())
            .map_err(|e| failure = e)
            .ok(),
    }
    .unwrap_or(V::Null);
    let mut out = vec![];
    for (group, suffix) in if p == "agy" {
        vec![("gemini", " · Gemini"), ("third", " · Claude/GPT")]
    } else {
        vec![("", "")]
    } {
        let mut v = if group.is_empty() {
            values.clone()
        } else {
            values[group].clone()
        };
        if !v.is_object() {
            v = json!({"source":if p=="agy"&&id!="agy"{"import_wait"}else if pending{"login"}else{failure}})
        }
        v["name"] = json!(format!("{name}{suffix}"));
        v["provider"] = json!(p);
        v["group"] = json!(group);
        v["id"] = json!(id);
        out.push(v);
    }
    out
}
/// Seconds between automatic readings.
fn interval() -> i64 {
    seconds(&read(CONFIG))
}
fn seconds(config: &V) -> i64 {
    config["interval_seconds"]
        .as_i64()
        .unwrap_or(300)
        .clamp(120, 86400)
}
fn cycle(once: bool) {
    let mut recorder = history::Recorder::new();
    let mut last = V::Null;
    let mut due = std::collections::HashMap::<String, i64>::new();
    loop {
        if let Some(c) = config() {
            if last != c {
                due.clear();
                last = c.clone();
            }
            let interval = seconds(&c);
            let force =
                REFRESH.swap(false, Ordering::AcqRel) || PathBuf::from("refresh.request").exists();
            if force {
                let _ = fs::remove_file("refresh.request");
            }
            let old = snapshot();
            let mut out = vec![];
            for a in c["accounts"].as_array().unwrap() {
                let id = a["id"].as_str().unwrap();
                if force || due.get(id).copied().unwrap_or(0) <= now() {
                    out.extend(collect(a));
                    due.insert(id.to_owned(), now() + interval);
                } else {
                    out.extend(
                        old.as_array()
                            .unwrap()
                            .iter()
                            .filter(|v| v["id"] == id)
                            .cloned(),
                    )
                }
            }
            recorder.record(&out);
            let data = V::Array(out);
            if data != old || data != read("usage.json") {
                let _ = save("usage.json", &data);
            }
        }
        if once {
            return;
        }
        thread::sleep(Duration::from_secs(2))
    }
}
fn api() {
    let Ok(listener) = std::net::TcpListener::bind("127.0.0.1:17842") else {
        return;
    };
    let mut key = fs::read_to_string("api.key").unwrap_or_default();
    if key.len() != 64 || !key.bytes().all(|b| b.is_ascii_hexdigit()) {
        let mut bytes = [0u8; 32];
        if getrandom::fill(&mut bytes).is_err() {
            return;
        }
        key = bytes.iter().map(|b| format!("{b:02x}")).collect();
        if fs::write("api.key", &key).is_err() {
            return;
        }
    }
    for mut stream in listener.incoming().flatten() {
        let started = std::time::Instant::now();
        let _ = stream.set_read_timeout(Some(Duration::from_secs(1)));
        let _ = stream.set_write_timeout(Some(Duration::from_secs(1)));
        let mut buf = [0; 8192];
        let mut len = 0;
        while started.elapsed() < Duration::from_secs(2)
            && len < buf.len()
            && !buf[..len].windows(4).any(|w| w == b"\r\n\r\n")
        {
            let Ok(n) = stream.read(&mut buf[len..]) else {
                break;
            };
            if n == 0 {
                break;
            }
            len += n;
        }
        let req = String::from_utf8_lossy(&buf[..len]);
        let ok = req.ends_with("\r\n\r\n")
            && req
                .lines()
                .any(|l| l == format!("Authorization: Bearer {key}"))
            && req
                .lines()
                .any(|l| l.eq_ignore_ascii_case("Host: 127.0.0.1:17842"))
            && !req
                .lines()
                .any(|l| l.to_ascii_lowercase().starts_with("origin:"));
        let (code, val) = if !ok {
            ("403 Forbidden", V::Null)
        } else {
            match req
                .lines()
                .next()
                .unwrap_or("")
                .split_whitespace()
                .collect::<Vec<_>>()
                .as_slice()
            {
                ["GET", "/api/v1/usage", _] => ("200 OK", snapshot()),
                ["GET", "/api/v1/health", _] => ("200 OK", json!({"ok":true})),
                ["GET", "/api/v1/accounts", _] => (
                    "200 OK",
                    config().unwrap_or_default()["accounts"]
                        .as_array()
                        .into_iter()
                        .flatten()
                        .map(|a| json!({"id":a["id"],"name":a["name"]}))
                        .collect(),
                ),
                ["GET", s, _] if s.starts_with("/api/v1/usage/") => (
                    "200 OK",
                    snapshot()
                        .as_array()
                        .unwrap()
                        .iter()
                        .filter(|a| a["provider"] == &s[14..])
                        .cloned()
                        .collect(),
                ),
                _ => ("404 Not Found", V::Null),
            }
        };
        let body = val.to_string();
        let _ = write!(
            stream,
            "HTTP/1.1 {code}\r\nContent-Type: application/json\r\nCache-Control: no-store\r\nConnection: close\r\nContent-Length: {}\r\n\r\n{body}",
            body.len()
        );
    }
}
fn main() -> std::io::Result<()> {
    let demo = env::args().any(|a| a == "--demo");
    let dir = if demo {
        env::temp_dir().join(format!("UsageMonitorDemo-{}", std::process::id()))
    } else {
        platform::data_dir().ok_or(std::io::ErrorKind::NotFound)?
    };
    if demo {
        fs::create_dir(&dir)?;
    } else {
        fs::create_dir_all(&dir)?;
    }
    platform::protect(&dir);
    env::set_current_dir(&dir)?;
    if demo {
        DEMO.store(true, Ordering::Relaxed);
        let mut rows = vec![];
        for (i, (provider, name, f, w)) in [
            ("codex", "Codex · Studio", 42, 68),
            ("claude", "Claude · Personal", 73, 35),
            ("agy", "AG · Gemini", 26, 54),
            ("agy", "AG · Claude/GPT", 92, 12),
        ]
        .iter()
        .enumerate()
        {
            rows.push(json!({"provider":provider,"name":name,"id":provider,"at":now(),"source":"demo","five_hour":{"used":f,"reset":now()+4400+i as i64*1700},"seven_day":{"used":w,"reset":now()+96700+i as i64*81000}}));
        }
        rows[2]["group"] = json!("gemini");
        rows[3]["group"] = json!("third");
        history::write(&history::demo(&rows))?;
        save("usage.json", &V::Array(rows))?;
        widget::show(env::args().any(|a| a == "--history"));
        return Ok(());
    }
    let once = env::args().any(|a| a == "--once");
    let lock = fs::OpenOptions::new()
        .create(true)
        .truncate(false)
        .write(true)
        .open("instance.lock")?;
    if lock.try_lock().is_err() {
        if !once {
            platform::show_running_instance();
        }
        return Ok(());
    }
    if !std::path::Path::new(CONFIG).exists() {
        save_config(&defaults())?
    }
    fs::create_dir_all("imports")?;
    if once {
        cycle(true);
        return Ok(());
    }
    platform::repair_autostart();
    if read(CONFIG)["api"] == true {
        thread::spawn(api);
    }
    thread::spawn(|| cycle(false));
    widget::show(false);
    Ok(())
}
#[test]
fn profiles() {
    assert_eq!(provider("claude25"), Some("claude"));
    assert_eq!(provider("codex../2"), None);
    assert_eq!(provider("agy2"), Some("agy"));
    assert!(defaults()["accounts"].as_array().unwrap().is_empty());
}

#[test]
fn codex_profiles_are_independent() {
    assert_eq!(provider("codex1"), None);
    assert!(engine::codex(None).is_none());
}
