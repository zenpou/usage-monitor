use super::{PathBuf, V, env, now, read, row, save, window};
use chrono::{DateTime, Datelike, FixedOffset, NaiveDateTime};
use serde_json::json;
use std::sync::Mutex;

fn reset(text: &str, at: i64) -> Option<i64> {
    let (local, zone) = text.trim().strip_suffix(')')?.rsplit_once(" (")?;
    let tz = FixedOffset::east_opt(
        match zone {
            "Asia/Tokyo" | "Asia/Seoul" => 9,
            "UTC" | "Etc/UTC" | "GMT" => 0,
            "Asia/Taipei" | "Asia/Shanghai" | "Asia/Singapore" => 8,
            _ => return None,
        } * 3600,
    )?;
    let now = DateTime::from_timestamp(at, 0)?.with_timezone(&tz);
    let year = now.year();
    let (prefix, clock) = local.rsplit_once(", ").unwrap_or(("", local));
    for y in [year, year + 1] {
        let date = if prefix.is_empty() {
            now.date_naive().format("%b %d, %Y").to_string()
        } else if prefix.contains(',') {
            prefix.to_owned()
        } else {
            format!("{prefix}, {y}")
        };
        for fmt in ["%b %d, %Y %I%P", "%b %d, %Y %I:%M%P", "%b %d, %Y %H:%M"] {
            let clock = if fmt.ends_with("%I%P")
                && !clock.contains(':')
                && (clock.ends_with("pm") || clock.ends_with("am"))
            {
                format!(
                    "{}:00{}",
                    &clock[..clock.len() - 2],
                    &clock[clock.len() - 2..]
                )
            } else {
                clock.to_owned()
            };
            if let Ok(dt) = NaiveDateTime::parse_from_str(
                &format!("{date} {clock}"),
                &fmt.replace("%I%P", "%I:%M%P"),
            ) {
                let mut stamp = dt.and_local_timezone(tz).single()?.timestamp();
                if prefix.is_empty() && stamp <= at {
                    stamp += 86400;
                }
                if stamp > at && stamp - at <= 604860 {
                    return Some(stamp);
                }
            }
        }
    }
    None
}
/// Oldest build whose `/usage` was verified to run locally, without a model call.
const MIN_VERSION: [u32; 3] = [2, 1, 312];
const GUARD_FILE: &str = "claude-blocked.json";
/// Pause after each consecutive doubtful reply; the last one repeats. A short network
/// outage must not stop the display for long, and a bad build must not run often.
const PAUSES: [i64; 5] = [0, 0, 3600, 6 * 3600, 86_400];

/// Stops queries that cost quota, or that repeatedly cannot be shown to be free.
///
/// A build that reported usage stays blocked. Replies that prove nothing (timeouts,
/// unreadable output) pause that account for longer and longer from the third in a row.
struct Guard(V);
/// Kept in memory as well, so that a failed write cannot lift a block.
static GUARD: Mutex<Option<Guard>> = Mutex::new(None);

impl Guard {
    fn blocked(&self, profile: &str, version: [u32; 3], at: i64) -> bool {
        let version = json!(version);
        let doubt = &self.0["doubts"][profile];
        self.0["spent"] == version
            || (doubt["version"] == version && doubt["until"].as_i64().is_some_and(|t| t > at))
    }
    fn spent(&mut self, version: [u32; 3]) {
        self.0["spent"] = json!(version);
    }
    fn doubt(&mut self, profile: &str, version: [u32; 3], at: i64) {
        let old = &self.0["doubts"][profile];
        let count = if old["version"] == json!(version) {
            old["count"].as_i64().unwrap_or(0) + 1
        } else {
            1
        };
        let step = usize::try_from(count - 1)
            .unwrap_or(0)
            .min(PAUSES.len() - 1);
        let until = at + PAUSES[step];
        self.0["doubts"][profile] = json!({"version":version,"count":count,"until":until});
    }
    /// Returns whether there was anything to clear.
    fn clear(&mut self, profile: &str) -> bool {
        self.0["doubts"]
            .as_object_mut()
            .is_some_and(|d| d.remove(profile).is_some())
    }
}
fn with_guard<T>(f: impl FnOnce(&mut Guard) -> T) -> T {
    let mut slot = GUARD.lock().unwrap_or_else(|e| e.into_inner());
    f(slot.get_or_insert_with(|| {
        let saved = read(GUARD_FILE);
        let doubts = saved["doubts"].as_object().cloned().unwrap_or_default();
        Guard(json!({"spent":saved["spent"],"doubts":doubts}))
    }))
}

fn version(text: &str) -> Option<[u32; 3]> {
    let v = text.trim().strip_suffix(" (Claude Code)")?;
    let v = v
        .split('.')
        .map(|n| n.parse().ok())
        .collect::<Option<Vec<u32>>>()?;
    v.try_into().ok()
}
/// True when the CLI reports that the query itself used the account.
fn spent(j: &V) -> bool {
    let positive = |v: &V| v.as_f64().is_some_and(|n| n > 0.);
    positive(&j["num_turns"])
        || positive(&j["total_cost_usd"])
        || TOKENS.iter().any(|k| positive(&j["usage"][*k]))
}
const TOKENS: [&str; 4] = [
    "input_tokens",
    "output_tokens",
    "cache_creation_input_tokens",
    "cache_read_input_tokens",
];
/// True only when every usage figure is present and zero.
fn free(j: &V) -> bool {
    let zero = |v: &V| v.as_f64() == Some(0.);
    zero(&j["num_turns"])
        && zero(&j["duration_api_ms"])
        && zero(&j["total_cost_usd"])
        && TOKENS.iter().all(|k| zero(&j["usage"][*k]))
}
fn parse(j: &V, at: i64) -> Option<V> {
    if j["subtype"] != "success" || j["is_error"] != false || !free(j) {
        return None;
    }
    let text = j["result"].as_str()?;
    if text.to_lowercase().contains("as of ") {
        return None;
    }
    let field = |label: &str, sec: i64| -> Option<V> {
        let part = text.lines().find_map(|l| l.trim().strip_prefix(label))?;
        let (p, t) = part.split_once("% used · resets ")?;
        let stamp = reset(t, at);
        if stamp.is_some_and(|v| v - at > sec + 60) {
            return None;
        }
        let w = window(p.trim().parse().ok(), stamp);
        (!w.is_null()).then_some(w)
    };
    Some(row(
        field("Current session:", 18000)?,
        field("Current week (all models):", 604800)?,
        at,
        "maxcli",
    ))
}
/// The first installed build that is known to answer `/usage` locally.
pub fn find() -> Result<(PathBuf, [u32; 3]), &'static str> {
    let found = super::clis("claude").unwrap_or_default();
    if found.is_empty() {
        return Err("cli_missing");
    }
    let mut failure = "error";
    for exe in found {
        match super::run(exe.clone(), &["--version"], 6).and_then(|s| version(&s)) {
            Some(v) if v >= MIN_VERSION => return Ok((exe, v)),
            Some(_) => failure = "cli_old",
            None => {}
        }
    }
    Err(failure)
}
/// Errors are the `source` values shown by the widget.
pub fn fetch_profile(profile: Option<&str>, plan: Option<&str>) -> Result<V, &'static str> {
    if env::var_os("ANTHROPIC_API_KEY").is_some() || env::var_os("ANTHROPIC_BASE_URL").is_some() {
        return Err("error");
    }
    let (exe, version) = find()?;
    let blocked = || with_guard(|g| g.blocked(profile.unwrap_or_default(), version, now()));
    if blocked() {
        return Err("cli_blocked");
    }
    query(exe, version, profile, plan)
        .ok_or_else(|| if blocked() { "cli_blocked" } else { "error" })
}
fn query(exe: PathBuf, version: [u32; 3], profile: Option<&str>, plan: Option<&str>) -> Option<V> {
    let run = |path: PathBuf, args: &[&str], seconds: u64| {
        super::run_profile(path, args, seconds, profile)
    };
    let (ok, status) = run(exe.clone(), &["auth", "status", "--json"], 8)?;
    if !ok {
        return None;
    }
    let auth: V = serde_json::from_str(&status).ok()?;
    let second = auth["subscriptionType"] == "max";
    if !matches_plan(&auth, second) || plan.is_some_and(|p| auth["subscriptionType"] != p) {
        return None;
    }
    let output = run(
        exe,
        &[
            "--setting-sources",
            "",
            "--settings",
            r#"{"disableAllHooks":true,"disableAutoMode":true,"autoMemoryEnabled":false}"#,
            "--strict-mcp-config",
            "--tools",
            "",
            "--no-session-persistence",
            "--max-turns",
            "0",
            "--output-format",
            "json",
            "-p",
            "--",
            "/usage",
        ],
        30,
    );
    let (ok, reply) = match output {
        Some((ok, s)) => (ok, serde_json::from_str(&s).unwrap_or(V::Null)),
        None => (false, V::Null),
    };
    with_guard(|g| {
        let name = profile.unwrap_or_default();
        let changed = if spent(&reply) {
            g.spent(version);
            true
        } else if free(&reply) {
            g.clear(name)
        } else {
            g.doubt(name, version, now());
            true
        };
        if changed {
            let _ = save(GUARD_FILE, &g.0);
        }
    });
    if !ok {
        return None;
    }
    let mut r = parse(&reply, now())?;
    if !second {
        r["source"] = V::from("procli");
    }
    Some(r)
}
#[test]
fn verify() {
    let at = DateTime::parse_from_rfc3339("2024-12-29T12:47:00+09:00")
        .unwrap()
        .timestamp();
    let mut j = serde_json::json!({"subtype":"success","is_error":false,"num_turns":0,"duration_api_ms":0,"total_cost_usd":0,"usage":{"input_tokens":0,"output_tokens":0,"cache_creation_input_tokens":0,"cache_read_input_tokens":0},"result":"Current session: 37% used · resets Dec 29, 3pm (Asia/Tokyo)\nCurrent week (all models): 61% used · resets Jan 3, 2025, 12am (Asia/Tokyo)\nLast 24h 88%"});
    let r = parse(&j, at).unwrap();
    assert_eq!(r["five_hour"]["reset"], at + 7980);
    assert_eq!(r["seven_day"]["reset"], 1735830000i64);
    assert_eq!(reset("Dec 29, 3:30pm (Asia/Tokyo)", at), Some(at + 9780));
    assert!(!spent(&j));
    j["num_turns"] = V::from(1);
    assert!(parse(&j, at).is_none());
    assert!(spent(&j));
    j["num_turns"] = V::from(0);
    j["usage"]["output_tokens"] = V::from(3);
    assert!(spent(&j));
    j["usage"]["output_tokens"] = V::from(0);
    j["result"] = V::from("Last 24h 88%");
    assert!(parse(&j, at).is_none());
}
#[test]
fn only_explicit_zeros_are_free() {
    let good = json!({"num_turns":0,"duration_api_ms":0,"total_cost_usd":0.0,"usage":{"input_tokens":0,"output_tokens":0,"cache_creation_input_tokens":0,"cache_read_input_tokens":0}});
    assert!(free(&good) && !spent(&good));
    assert!(!free(&V::Null) && !spent(&V::Null));
    for key in ["num_turns", "duration_api_ms", "total_cost_usd", "usage"] {
        let mut j = good.clone();
        j.as_object_mut().unwrap().remove(key);
        assert!(!free(&j) && !spent(&j), "{key}");
    }
    let mut slow = good.clone();
    slow["duration_api_ms"] = json!(900);
    assert!(!free(&slow));
    for key in TOKENS {
        let mut j = good.clone();
        j["usage"][key] = json!(1);
        assert!(!free(&j) && spent(&j), "{key}");
    }
    for key in ["num_turns", "total_cost_usd"] {
        let mut j = good.clone();
        j[key] = json!(0.5);
        assert!(!free(&j) && spent(&j), "{key}");
    }
}
#[test]
fn guard_stops_repeated_queries() {
    let (old, new) = ([2, 1, 400], [2, 1, 401]);
    let mut g = Guard(json!({"spent":null,"doubts":{}}));
    g.doubt("claude", old, 0);
    g.doubt("claude", old, 300);
    assert!(!g.blocked("claude", old, 600));
    // One good reply starts the count over.
    assert!(g.clear("claude") && !g.clear("claude"));
    for at in [0, 300, 600] {
        g.doubt("claude", old, at);
    }
    assert!(g.blocked("claude", old, 601));
    assert!(!g.blocked("claude2", old, 601));
    assert!(!g.blocked("claude", new, 601));
    // Still unproven after each pause: one query, then a longer pause.
    let mut at = 600;
    for pause in [3600, 6 * 3600, 86_400, 86_400] {
        assert!(g.blocked("claude", old, at + pause - 1));
        at += pause;
        assert!(!g.blocked("claude", old, at));
        g.doubt("claude", old, at);
    }
    g.spent(new);
    assert!(g.blocked("claude2", new, i64::MAX) && !g.blocked("claude2", old, 0));
}
#[test]
fn versions() {
    assert_eq!(version("2.1.358 (Claude Code)\r\n"), Some([2, 1, 358]));
    assert!(version("2.1.312 (Claude Code)").unwrap() >= MIN_VERSION);
    assert!(version("2.1.201 (Claude Code)").unwrap() < MIN_VERSION);
    assert!(version("2.2.0 (Claude Code)").unwrap() > MIN_VERSION);
    for bad in ["2.1.358", "2.1 (Claude Code)", "2.1.x (Claude Code)", ""] {
        assert!(version(bad).is_none());
    }
}

fn matches_plan(j: &V, second: bool) -> bool {
    j["loggedIn"] == true
        && j["authMethod"] == "claude.ai"
        && j["apiProvider"] == "firstParty"
        && j["subscriptionType"] == if second { "max" } else { "pro" }
}
#[test]
fn exclude_pro() {
    let mut j = serde_json::json!({"loggedIn":true,"subscriptionType":"pro","authMethod":"claude.ai","apiProvider":"firstParty"});
    assert!(!matches_plan(&j, true));
    assert!(matches_plan(&j, false));
    j["subscriptionType"] = V::from("max");
    assert!(matches_plan(&j, true));
    assert!(!matches_plan(&j, false));
}
