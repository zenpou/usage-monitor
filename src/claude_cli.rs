use super::{PathBuf, V, env, now, row, window};
use chrono::{DateTime, Datelike, FixedOffset, NaiveDateTime};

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
fn parse(j: &V, at: i64) -> Option<V> {
    if j["subtype"] != "success"
        || j["is_error"] != false
        || j["num_turns"] != 0
        || j["duration_api_ms"] != 0
        || j["total_cost_usd"].as_f64() != Some(0.)
    {
        return None;
    }
    for k in [
        "input_tokens",
        "output_tokens",
        "cache_creation_input_tokens",
        "cache_read_input_tokens",
    ] {
        if j["usage"][k] != 0 {
            return None;
        }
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
pub fn fetch_profile(profile: Option<&str>, plan: Option<&str>) -> Option<V> {
    let run = |path: PathBuf, args: &[&str], seconds: u64| {
        super::run_profile(path, args, seconds, profile)
    };
    let exe = super::cli("claude")?;
    if env::var_os("ANTHROPIC_API_KEY").is_some() || env::var_os("ANTHROPIC_BASE_URL").is_some() {
        return None;
    }
    // Only automate a CLI build whose local /usage command was tested.
    if run(exe.clone(), &["--version"], 6)?.trim() != "2.1.312 (Claude Code)" {
        return None;
    }
    let status = run(exe.clone(), &["auth", "status", "--json"], 8)?;
    let auth: V = serde_json::from_str(&status).ok()?;
    let second = auth["subscriptionType"] == "max";
    if !matches_plan(&auth, second) || plan.is_some_and(|p| auth["subscriptionType"] != p) {
        return None;
    }
    let s = run(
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
    )?;
    let mut r = parse(&serde_json::from_str(&s).ok()?, now())?;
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
    j["num_turns"] = V::from(1);
    assert!(parse(&j, at).is_none());
    j["num_turns"] = V::from(0);
    j["result"] = V::from("Last 24h 88%");
    assert!(parse(&j, at).is_none());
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
