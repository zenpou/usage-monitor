//! What the widget shows, independent of the operating system.
use crate::{engine::now, platform};
use chrono::{DateTime, Datelike, FixedOffset, Timelike};
use serde_json::Value;

#[derive(Clone, Default)]
pub struct Limit {
    pub used: Option<i64>,
    pub reset: Option<i64>,
}

#[derive(Clone, Default)]
pub struct Row {
    pub id: String,
    /// Separate quota within one account.
    pub group: String,
    pub provider: String,
    pub name: String,
    pub five_hour: Limit,
    pub seven_day: Limit,
    pub source: String,
    pub at: i64,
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

pub fn rows(snapshot: &Value) -> Vec<Row> {
    let first = |values: [String; 3]| values.into_iter().find(|v| !v.is_empty());
    snapshot
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|item| {
            let id = text(&item["id"]);
            if id.is_empty() {
                return None;
            }
            let provider = text(&item["provider"]);
            Some(Row {
                name: first([text(&item["name"]), provider.clone(), id.clone()])?,
                id,
                group: text(&item["group"]),
                provider,
                five_hour: limit(&item["five_hour"]),
                seven_day: limit(&item["seven_day"]),
                source: text(&item["source"]),
                at: item["at"].as_i64().unwrap_or(0),
            })
        })
        .collect()
}

/// Rows shown at once.
#[cfg(target_os = "macos")]
pub const PAGE_ROWS: usize = 6;
#[cfg(target_os = "macos")]
pub fn pages(rows: usize) -> usize {
    rows.div_ceil(PAGE_ROWS).max(1)
}

impl Row {
    pub fn color(&self) -> [u8; 3] {
        match self.provider.as_str() {
            "codex" => [114, 204, 255],
            "claude" => [255, 176, 132],
            "agy" => [124, 225, 191],
            _ => [190, 188, 255],
        }
    }
    pub fn hint(&self) -> String {
        match self.source.as_str() {
            "login" => "未接続 · 右クリックで認証".into(),
            "error" => "取得できません".into(),
            "cli_missing" => "公式CLIが見つかりません".into(),
            "cli_old" => "Claude Code の更新が必要".into(),
            "cli_blocked" => "安全のため取得を停止中".into(),
            "import_wait" => "JSON 待ち".into(),
            _ if self.at > 0 => format!("{}分前  更新", (now() - self.at).max(0) / 60),
            _ => "確認中".into(),
        }
    }
}

pub fn used(value: Option<i64>) -> String {
    value.map_or_else(|| "—".into(), |n| format!("{n}%"))
}

pub fn remaining(reset: Option<i64>) -> String {
    let Some(reset) = reset else {
        return "—".into();
    };
    let seconds = reset - now();
    if seconds <= 0 {
        return "更新待ち".into();
    }
    let minutes = (seconds + 59) / 60;
    if minutes >= 24 * 60 {
        return format!("{}日{}h", minutes / (24 * 60), (minutes / 60) % 24);
    }
    if minutes >= 60 {
        return format!("{}h{:02}m", minutes / 60, minutes % 60);
    }
    format!("{minutes}分")
}

pub const FIVE_HOURS: i64 = 5 * 3600;
pub const WEEK: i64 = 7 * 86_400;

/// How much of the window has passed, from 0 to 1. Above the used share means a
/// slower pace than the limit allows. Unknown without a plausible reset time.
pub fn elapsed(reset: Option<i64>, window: i64) -> Option<f64> {
    elapsed_at(reset?, window, now())
}
fn elapsed_at(reset: i64, window: i64, now: i64) -> Option<f64> {
    let left = reset - now;
    // Reported reset times may be rounded up by a few seconds.
    (left > 0 && left <= window + 60).then(|| (1. - left as f64 / window as f64).max(0.))
}

/// Date and time of the reset in the computer's time zone; empty when unknown.
pub fn until(reset: Option<i64>) -> String {
    let now = now();
    reset
        .filter(|r| *r > now)
        .and_then(|r| format_until(r, platform::utc_offset(r), now, platform::utc_offset(now)))
        .unwrap_or_default()
}

fn format_until(reset: i64, offset: i32, now: i64, now_offset: i32) -> Option<String> {
    let local = |at: i64, offset: i32| {
        Some(DateTime::from_timestamp(at, 0)?.with_timezone(&FixedOffset::east_opt(offset)?))
    };
    // Services report the end of a window within a second or so of the full minute.
    let t = local((reset + 30).div_euclid(60) * 60, offset)?;
    let today = local(now, now_offset)?.date_naive();
    let day = if t.date_naive() == today {
        "今日".to_string()
    } else if Some(t.date_naive()) == today.succ_opt() {
        "明日".to_string()
    } else {
        let weekday =
            ["月", "火", "水", "木", "金", "土", "日"][t.weekday().num_days_from_monday() as usize];
        format!("{}/{}({weekday})", t.month(), t.day())
    };
    Some(format!("{day} {}:{:02} まで", t.hour(), t.minute()))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reset_dates_are_local() {
        // 2027-01-01 13:59:30 in Tokyo.
        let now = 1_798_779_570;
        let jst = 9 * 3600;
        let show = |reset, offset| format_until(reset, offset, now, offset).unwrap();
        assert_eq!(show(now + 30 + 12_600, jst), "今日 17:30 まで");
        assert_eq!(show(now + 29 + 12_600, jst), "今日 17:30 まで");
        assert_eq!(show(now + 30 + 10 * 3600, jst), "明日 0:00 まで");
        assert_eq!(
            show(now + 30 + 20 * 3600 + 6 * 86_400, jst),
            "1/8(金) 10:00 まで"
        );
        assert_eq!(show(now + 30 + 12_600, 0), "今日 8:30 まで");
        assert_eq!(until(None), "");
    }

    #[test]
    fn elapsed_share_of_the_window() {
        assert_eq!(elapsed_at(1000 + FIVE_HOURS, FIVE_HOURS, 1000), Some(0.));
        assert_eq!(
            elapsed_at(1000 + FIVE_HOURS / 4, FIVE_HOURS, 1000),
            Some(0.75)
        );
        assert_eq!(elapsed_at(1030 + WEEK, WEEK, 1000), Some(0.));
        assert_eq!(elapsed_at(1000 + 2 * WEEK, WEEK, 1000), None);
        assert_eq!(elapsed_at(1000, WEEK, 1000), None);
        assert_eq!(elapsed(None, WEEK), None);
    }

    #[test]
    fn rows_need_an_id_and_fall_back_to_a_name() {
        let r = rows(&serde_json::json!([
            {"id":"codex","provider":"codex","five_hour":{"used":41.6}},
            {"provider":"claude"}
        ]));
        assert_eq!(r.len(), 1);
        assert_eq!(r[0].name, "codex");
        assert_eq!(r[0].five_hour.used, Some(42));
        assert!(rows(&serde_json::json!({"accounts":[]})).is_empty());
    }
}
