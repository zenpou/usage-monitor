//! Local record of how the displayed percentages changed.
//!
//! One JSON line per change, holding only a time, an account id and two percentages.
use crate::engine::now;
use serde_json::{Value, json};
use std::{
    collections::HashMap,
    fs,
    io::{self, Write},
    time::SystemTime,
};

const FILE: &str = "history.jsonl";
const KEEP: i64 = 90 * 86_400;
/// An unchanged value is repeated this often, so that missing data can be told apart.
const REPEAT: i64 = 1800;

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Point {
    pub at: i64,
    pub five_hour: Option<i64>,
    pub seven_day: Option<i64>,
}
pub type History = HashMap<String, Vec<Point>>;

pub fn key(id: &str, group: &str) -> String {
    format!("{id}|{group}")
}
/// How long a value is taken to hold when nothing newer was recorded.
/// An unchanged value comes at most REPEAT + interval later; one failed reading is allowed for.
pub fn gap(interval: i64) -> i64 {
    REPEAT + 2 * interval + 60
}
fn line(key: &str, p: &Point) -> String {
    format!(
        "{}\n",
        json!({"at":p.at,"key":key,"five_hour":p.five_hour,"seven_day":p.seven_day})
    )
}
fn parse(text: &str, since: i64) -> History {
    let mut all = History::new();
    for l in text.lines() {
        let Ok(v) = serde_json::from_str::<Value>(l) else {
            continue;
        };
        let (Some(at), Some(key)) = (v["at"].as_i64(), v["key"].as_str()) else {
            continue;
        };
        let used = |k: &str| v[k].as_i64().filter(|n| (0..=100).contains(n));
        if at >= since {
            all.entry(key.to_owned()).or_default().push(Point {
                at,
                five_hour: used("five_hour"),
                seven_day: used("seven_day"),
            });
        }
    }
    for points in all.values_mut() {
        points.sort_by_key(|p| p.at);
    }
    all
}
pub fn load() -> History {
    parse(&fs::read_to_string(FILE).unwrap_or_default(), now() - KEEP)
}
/// Changes whenever something was recorded.
pub fn changed() -> Option<SystemTime> {
    fs::metadata(FILE).ok()?.modified().ok()
}
pub fn write(all: &History) -> io::Result<()> {
    let text: String = all
        .iter()
        .flat_map(|(k, points)| points.iter().map(move |p| line(k, p)))
        .collect();
    fs::write("history.new", text)?;
    fs::rename("history.new", FILE)
}

/// Recorded while the clock was wrong, and so no guide to what comes next.
fn ahead(at: i64, now: i64) -> bool {
    at > now + 300
}

pub struct Recorder {
    last: HashMap<String, Point>,
    cleaned: i64,
}
impl Recorder {
    pub fn new() -> Self {
        let mut recorder = Self {
            last: HashMap::new(),
            cleaned: 0,
        };
        recorder.clean(now());
        recorder
    }
    /// Drops old and damaged lines, such as one cut off by a power failure.
    /// Returns false when the file could not be made safe to append to.
    fn clean(&mut self, at: i64) -> bool {
        let text = match fs::read_to_string(FILE) {
            Ok(text) => text,
            Err(e) if e.kind() == io::ErrorKind::NotFound => String::new(),
            Err(_) => return false,
        };
        let all = parse(&text, at - KEEP);
        let damaged = all.values().map(Vec::len).sum::<usize>() != text.lines().count()
            || !(text.is_empty() || text.ends_with('\n'));
        if damaged && write(&all).is_err() {
            return false;
        }
        self.cleaned = at;
        self.last = all
            .into_iter()
            .filter_map(|(k, points)| {
                let past = points.into_iter().rfind(|p| !ahead(p.at, at))?;
                Some((k, past))
            })
            .collect();
        true
    }
    pub fn record(&mut self, rows: &[Value]) {
        let at = now();
        if !(0..=86_400).contains(&(at - self.cleaned)) && !self.clean(at) {
            return;
        }
        let new = self.changes(rows, at);
        if new.is_empty() {
            return;
        }
        let text: String = new.iter().map(|(k, p)| line(k, p)).collect();
        let written = fs::OpenOptions::new()
            .create(true)
            .append(true)
            .open(FILE)
            .and_then(|mut f| f.write_all(text.as_bytes()));
        match written {
            Ok(()) => self.last.extend(new),
            // Part of a line may have been written, so check the file before the next try.
            Err(_) => self.cleaned = 0,
        }
    }
    fn changes(&self, rows: &[Value], now: i64) -> Vec<(String, Point)> {
        let mut new = vec![];
        for row in rows {
            let (Some(at), Some(id)) = (row["at"].as_i64(), row["id"].as_str()) else {
                continue;
            };
            // An imported value keeps its time while it stays valid, for up to an hour.
            let at = if row["source"] == "import" { now } else { at };
            let key = key(id, row["group"].as_str().unwrap_or_default());
            let p = Point {
                at,
                five_hour: row["five_hour"]["used"].as_i64(),
                seven_day: row["seven_day"]["used"].as_i64(),
            };
            if let Some(old) = self.last.get(&key).filter(|old| !ahead(old.at, now)) {
                let same = (old.five_hour, old.seven_day) == (p.five_hour, p.seven_day);
                if at <= old.at || (same && at - old.at < REPEAT) {
                    continue;
                }
            }
            new.push((key, p));
        }
        new
    }
}

/// Made-up history for the demo, shaped like real use.
pub fn demo(rows: &[Value]) -> History {
    let end = now();
    let mut all = History::new();
    for (i, row) in rows.iter().enumerate() {
        let i = i as i64;
        let (five, week) = (&row["five_hour"], &row["seven_day"]);
        let last = |w: &Value| {
            (
                w["used"].as_i64().unwrap_or(0),
                w["reset"].as_i64().unwrap_or(end),
            )
        };
        let ((f, f_reset), (w, w_reset)) = (last(five), last(week));
        let points = (0..30 * 48)
            .rev()
            .map(|n| {
                let at = end - n * 1800;
                // Share of the window that had passed, compared with now.
                let share = |reset: i64, length: i64, used: i64| {
                    let passed = |t: i64| length - (reset - t).rem_euclid(length);
                    let full = used * length / passed(end).max(1);
                    let turn = (reset - at).div_euclid(length);
                    let full = full * (10 - (turn * (i + 3)) % 7) / 10;
                    (full * passed(at) / length).clamp(0, 100)
                };
                Point {
                    at,
                    five_hour: Some(share(f_reset, 5 * 3600, f)),
                    seven_day: Some(share(w_reset, 7 * 86_400, w)),
                }
            })
            .collect();
        let id = row["id"].as_str().unwrap_or_default();
        all.insert(key(id, row["group"].as_str().unwrap_or_default()), points);
    }
    all
}

#[cfg(test)]
mod tests {
    use super::*;

    fn row(at: i64, five: Option<i64>, week: i64) -> Value {
        json!({"id":"agy","group":"gemini","at":at,"five_hour":{"used":five},"seven_day":{"used":week}})
    }
    fn recorder() -> Recorder {
        Recorder {
            last: HashMap::new(),
            cleaned: 0,
        }
    }
    /// Records a row as if it was written, and returns how many lines it made.
    fn add(r: &mut Recorder, row: Value, now: i64) -> usize {
        let new = r.changes(&[row], now);
        let count = new.len();
        r.last.extend(new);
        count
    }

    #[test]
    fn records_changes_and_repeats() {
        let mut r = recorder();
        assert_eq!(add(&mut r, row(1000, Some(5), 9), 1000), 1);
        // The same reading, and an unchanged newer one, add nothing.
        assert_eq!(add(&mut r, row(1000, Some(5), 9), 1100), 0);
        assert_eq!(add(&mut r, row(1300, Some(5), 9), 1300), 0);
        assert_eq!(add(&mut r, row(1600, Some(6), 9), 1600), 1);
        let later = 1600 + REPEAT;
        assert_eq!(add(&mut r, row(later, Some(6), 9), later), 1);
        // Failed readings carry no time.
        assert_eq!(add(&mut r, json!({"id":"agy","source":"error"}), later), 0);
    }

    #[test]
    fn a_reading_that_was_not_written_is_tried_again() {
        let r = recorder();
        assert_eq!(r.changes(&[row(1000, Some(5), 9)], 1000).len(), 1);
        assert_eq!(r.changes(&[row(1000, Some(5), 9)], 1002).len(), 1);
    }

    #[test]
    fn imports_are_repeated_while_valid() {
        let mut r = recorder();
        let mut import = row(1000, Some(5), 9);
        import["source"] = json!("import");
        assert_eq!(add(&mut r, import.clone(), 1000), 1);
        assert_eq!(add(&mut r, import.clone(), 1300), 0);
        assert_eq!(add(&mut r, import, 1000 + REPEAT), 1);
        assert_eq!(r.last["agy|gemini"].at, 1000 + REPEAT);
    }

    #[test]
    fn recording_continues_after_the_clock_ran_ahead() {
        let mut r = recorder();
        assert_eq!(add(&mut r, row(90_000, Some(5), 9), 90_000), 1);
        assert_eq!(add(&mut r, row(1000, Some(5), 9), 1000), 1);
        assert_eq!(add(&mut r, row(1300, Some(5), 9), 1300), 0);
    }

    #[test]
    fn reads_back_and_skips_damage() {
        let point = |at, five_hour, used| Point {
            at,
            five_hour,
            seven_day: Some(used),
        };
        let text = line("agy|gemini", &point(1000, None, 9))
            + &line("agy|gemini", &point(2000, Some(1), 10));
        let all = parse(&(text + "{\"at\":30"), 1500);
        assert_eq!(all.len(), 1);
        assert_eq!(all["agy|gemini"], [point(2000, Some(1), 10)]);
    }
}
