#[path = "claude_cli.rs"]
pub mod claude_cli;
use crate::platform;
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
    run_profile(path, args, seconds, None).and_then(|(ok, out)| ok.then_some(out))
}
pub fn profile_dir(name: &str) -> Option<PathBuf> {
    let d = env::current_dir().ok()?.join("profiles").join(name);
    d.join("ready").is_file().then_some(d)
}
pub fn cli(p: &str) -> Option<PathBuf> {
    clis(p)?.into_iter().next()
}
/// Every installed copy, in order of preference. An explicit override is the only entry.
pub fn clis(p: &str) -> Option<Vec<PathBuf>> {
    let override_path = env::var_os(format!("USAGE_MONITOR_{}_EXE", p.to_ascii_uppercase()));
    if let Some(o) = override_path {
        let path = PathBuf::from(o);
        return (path.is_absolute() && platform::is_executable(&path)).then_some(vec![path]);
    }
    Some(
        platform::cli_candidates(p)?
            .into_iter()
            .filter(|x| x.is_absolute() && platform::is_executable(x))
            .collect(),
    )
}
fn run_profile(
    path: PathBuf,
    args: &[&str],
    seconds: u64,
    profile: Option<&str>,
) -> Option<(bool, String)> {
    let mut cmd = Command::new(&path);
    platform::prepare(&mut cmd, &path);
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
    let named_claude = path
        .file_stem()
        .is_some_and(|s| s.eq_ignore_ascii_case("claude"));
    if named_claude || profile.is_some_and(|p| p.starts_with("claude")) {
        // Builds that honor TZ then report reset times without a regional zone.
        cmd.env("TZ", "UTC");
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
            return Some((status.success(), reader.join().ok()??));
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
            // A full bucket can be reported as slightly more than 1.
            let left = v["remaining_fraction"].as_f64();
            let left = left.map(|x| if x <= 1.05 { x.min(1.) } else { x });
            window(left.map(|x| 100. * (1. - x)), r)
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

#[test]
fn agy_full_bucket_is_unused() {
    let weekly = |fraction: V| {
        let j = json!({"status":"SUCCESS","num_turns":0,"command":{"data":{"groups":[{"name":"Gemini Models","buckets":[
            {"window":"5h","remaining_fraction":0.68},
            {"window":"weekly","remaining_fraction":fraction}
        ]}]}}});
        agy(&j).unwrap()["gemini"]["seven_day"]["used"].clone()
    };
    assert_eq!(weekly(json!(0.92067665)), 8);
    assert_eq!(weekly(json!(1)), 0);
    // Just after a refill the service can report slightly more than everything.
    assert_eq!(weekly(json!(1.0004)), 0);
    // Anything further off is not a fraction; showing nothing is safer than 0%.
    assert!(weekly(json!(92.0)).is_null());
    assert!(weekly(json!(-0.5)).is_null());
}
