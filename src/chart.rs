//! Layout of the history window, as rectangles and text both systems can draw.
use crate::{
    history::{History, Point, key},
    platform,
    view::{Row, used},
};
use chrono::{DateTime, Datelike, FixedOffset, Timelike};

pub const SIZE: (f64, f64) = (760., 560.);
pub const MIN: (f64, f64) = (480., 340.);
/// Selectable periods in days.
const PERIODS: [(i64, &str); 3] = [(1, "24時間"), (7, "7日"), (30, "30日")];

const FIVE_HOUR: [u8; 3] = [57, 135, 229];
const SEVEN_DAY: [u8; 3] = [217, 89, 38];
const BRIGHT: [u8; 3] = [238, 243, 250];
const MUTED: [u8; 3] = [153, 170, 190];

pub enum Shape {
    Rect {
        area: [f64; 4],
        color: [u8; 3],
    },
    Text {
        area: [f64; 4],
        text: String,
        size: f64,
        color: [u8; 3],
        bold: bool,
        right: bool,
    },
}
pub struct View<'a> {
    pub size: (f64, f64),
    pub background: [u8; 3],
    pub rows: &'a [Row],
    pub history: &'a History,
    pub days: i64,
    pub now: i64,
    /// How long a recorded value holds without a newer one.
    pub gap: i64,
    pub cursor: Option<(f64, f64)>,
}

pub fn period(saved: &serde_json::Value) -> i64 {
    let days = saved.as_i64().unwrap_or(1);
    PERIODS.iter().find(|p| p.0 == days).map_or(1, |p| p.0)
}
fn button(index: usize) -> [f64; 4] {
    [20. + 72. * index as f64, 14., 66., 26.]
}
fn inside([x, y, w, h]: [f64; 4], (px, py): (f64, f64)) -> bool {
    px >= x && px < x + w && py >= y && py < y + h
}
/// The period whose button is at this position.
pub fn clicked(at: (f64, f64)) -> Option<i64> {
    (0..PERIODS.len())
        .find(|i| inside(button(*i), at))
        .map(|i| PERIODS[i].0)
}
fn mix(a: [u8; 3], b: [u8; 3], share: f64) -> [u8; 3] {
    std::array::from_fn(|i| (a[i] as f64 * share + b[i] as f64 * (1. - share)).round() as u8)
}
fn local(at: i64) -> Option<DateTime<FixedOffset>> {
    let zone = FixedOffset::east_opt(platform::utc_offset(at))?;
    Some(DateTime::from_timestamp(at, 0)?.with_timezone(&zone))
}

/// Lowest and highest value within each of `count` equal slices of the period.
fn slices(
    points: &[Point],
    value: fn(&Point) -> Option<i64>,
    (start, end): (i64, i64),
    gap: i64,
    count: usize,
) -> Vec<Option<(i64, i64)>> {
    let mut out: Vec<Option<(i64, i64)>> = vec![None; count];
    let slice = |t: i64| {
        let i = (t - start) as i128 * count as i128 / (end - start).max(1) as i128;
        (i.max(0) as usize).min(count.saturating_sub(1))
    };
    for (i, p) in points.iter().enumerate() {
        let next = points.get(i + 1).map_or(end, |n| n.at);
        let (from, to) = (p.at.max(start), next.min(p.at + gap).min(end));
        let Some(v) = value(p).filter(|_| to >= from && count > 0) else {
            continue;
        };
        for s in &mut out[slice(from)..=slice(to)] {
            *s = Some(s.map_or((v, v), |(low, high)| (low.min(v), high.max(v))));
        }
    }
    out
}
fn value_at(points: &[Point], at: i64, gap: i64) -> Option<&Point> {
    let i = points.partition_point(|p| p.at <= at);
    points[..i].last().filter(|p| at < p.at + gap)
}

pub fn scene(v: &View) -> Vec<Shape> {
    let (width, height) = v.size;
    let mut out = vec![Shape::Rect {
        area: [0., 0., width, height],
        color: v.background,
    }];
    let tint = |color, share| mix(color, v.background, share);
    for (i, (days, label)) in PERIODS.iter().enumerate() {
        let on = *days == v.days;
        let [x, y, w, h] = button(i);
        out.push(Shape::Rect {
            area: [x, y, w, h],
            color: tint(BRIGHT, if on { 0.24 } else { 0.08 }),
        });
        out.push(text(
            [x + 10., y + 4., w - 12., 18.],
            *label,
            12.,
            if on { BRIGHT } else { MUTED },
        ));
    }
    for (x, color, label) in [(186., FIVE_HOUR, "5時間枠"), (96., SEVEN_DAY, "週間枠")] {
        out.push(Shape::Rect {
            area: [width - x, 25., 14., 4.],
            color,
        });
        out.push(text([width - x + 20., 18., 64., 18.], label, 12., MUTED));
    }
    if v.rows.is_empty() {
        out.push(text(
            [24., 70., width - 48., 24.],
            "アカウントを追加すると、ここに推移が表示されます",
            14.,
            MUTED,
        ));
        return out;
    }

    let columns = match v.rows.len() {
        1 => 1,
        9.. if width >= 700. => 3,
        _ => 2,
    };
    let lines = v.rows.len().div_ceil(columns);
    let (top, left, space) = (54., 20., 20.);
    let w = (width - 2. * left - space * (columns - 1) as f64) / columns as f64;
    let h = (height - top - 8.) / lines as f64;
    for (i, row) in v.rows.iter().enumerate() {
        let x = left + (w + space) * (i % columns) as f64;
        let y = top + h * (i / columns) as f64;
        panel(v, row, [x, y, w, h], &mut out);
    }
    out
}

fn text(area: [f64; 4], text: impl Into<String>, size: f64, color: [u8; 3]) -> Shape {
    Shape::Text {
        area,
        text: text.into(),
        size,
        color,
        bold: false,
        right: false,
    }
}
fn right(shape: Shape) -> Shape {
    match shape {
        Shape::Text {
            area,
            text,
            size,
            color,
            bold,
            ..
        } => Shape::Text {
            area,
            text,
            size,
            color,
            bold,
            right: true,
        },
        other => other,
    }
}

fn panel(v: &View, row: &Row, [x, y, w, h]: [f64; 4], out: &mut Vec<Shape>) {
    let none = vec![];
    let points = v.history.get(&key(&row.id, &row.group)).unwrap_or(&none);
    let (start, end) = (v.now - v.days * 86_400, v.now);
    // Many accounts in a small window leave no room for the times below.
    let labels = h >= 64.;
    let below = if labels { 28. } else { 4. };
    let plot = [x + 26., y + 26., w - 26., (h - 26. - below).max(4.)];
    let [px, py, pw, ph] = plot;
    let level = |n: i64| py + ph * (100 - n) as f64 / 100.;
    let tint = |color, share| mix(color, v.background, share);

    // The pointer replaces the current values with those at its position.
    let hover = v.cursor.filter(|c| inside(plot, *c)).map(|(cx, _)| {
        let at = start + ((cx - px) / pw * (end - start) as f64) as i64;
        (cx, at, value_at(points, at, v.gap))
    });
    let (five, week, when) = match hover {
        Some((_, at, p)) => (
            p.and_then(|p| p.five_hour),
            p.and_then(|p| p.seven_day),
            local(at).map_or_else(String::new, |t| {
                format!(
                    "{}/{} {}:{:02}   ",
                    t.month(),
                    t.day(),
                    t.hour(),
                    t.minute()
                )
            }),
        ),
        None => (row.five_hour.used, row.seven_day.used, String::new()),
    };
    let wide = w >= 280.;
    let values = match hover {
        Some(_) if !wide => format!("{when}{} / {}", used(five), used(week)),
        _ => format!("{when}5時間 {}   週間 {}", used(five), used(week)),
    };
    let split = w - match hover {
        None => 140.,
        Some(_) if wide => 216.,
        Some(_) => 160.,
    };
    out.push(Shape::Text {
        area: [x, y, split, 20.],
        text: row.name.clone(),
        size: 13.,
        color: BRIGHT,
        bold: true,
        right: false,
    });
    out.push(right(text(
        [x + split, y + 1., w - split, 20.],
        values,
        12.,
        MUTED,
    )));

    for n in [0, 50, 100] {
        out.push(Shape::Rect {
            area: [px, level(n), pw, 1.],
            color: tint(BRIGHT, if n == 0 { 0.3 } else { 0.12 }),
        });
        out.push(right(text(
            [x, level(n) - 8., 20., 16.],
            n.to_string(),
            10.,
            MUTED,
        )));
    }
    let step = match v.days {
        1 => 6 * 3600,
        7 => 86_400,
        _ => 5 * 86_400,
    };
    let offset = platform::utc_offset(start) as i64;
    let mut tick = ((start + offset).div_euclid(step) + 1) * step - offset;
    let mut free = px;
    while tick < end {
        let tx = px + pw * (tick - start) as f64 / (end - start) as f64;
        out.push(Shape::Rect {
            area: [tx, py, 1., ph],
            color: tint(BRIGHT, 0.08),
        });
        if let Some(t) = local(tick).filter(|_| labels && tx >= free && tx + 34. <= px + pw) {
            let label = if v.days == 1 {
                format!("{}:{:02}", t.hour(), t.minute())
            } else {
                format!("{}/{}", t.month(), t.day())
            };
            out.push(text([tx, py + ph + 3., 40., 16.], label, 10., MUTED));
            free = tx + 40.;
        }
        tick += step;
    }

    let count = pw.max(1.) as usize;
    let range = (start, end);
    let five = slices(points, |p| p.five_hour, range, v.gap, count);
    let week = slices(points, |p| p.seven_day, range, v.gap, count);
    // Neighbouring slices with the same extent become one rectangle.
    let runs = |values: &[Option<(i64, i64)>], draw: &mut dyn FnMut(f64, f64, i64, i64)| {
        let mut from = 0;
        for i in 1..=values.len() {
            if i == values.len() || values[i] != values[from] {
                if let Some((low, high)) = values[from] {
                    draw(px + from as f64, (i - from) as f64, low, high);
                }
                from = i;
            }
        }
    };
    let highest: Vec<_> = five
        .iter()
        .map(|s| s.map(|(_, high)| (high, high)))
        .collect();
    // Thirty days hold too many resets for an outline to stay readable.
    let outline = v.days < 30;
    runs(&highest, &mut |rx, rw, _, high| {
        // Zero still shows, unlike a missing value.
        let top = level(high).min(level(0) - 1.);
        out.push(Shape::Rect {
            area: [rx, top, rw, level(0) - top],
            color: tint(FIVE_HOUR, if outline { 0.28 } else { 0.6 }),
        });
    });
    if outline {
        let mut before = None;
        runs(&highest, &mut |rx, rw, _, high| {
            let top = level(high);
            out.push(Shape::Rect {
                area: [rx, top - 1., rw, 2.],
                color: FIVE_HOUR,
            });
            if let Some((end, last)) = before.filter(|(end, _)| *end == rx) {
                let (upper, lower) = (top.min(last), top.max(last));
                out.push(Shape::Rect {
                    area: [end, upper, 1., lower - upper],
                    color: FIVE_HOUR,
                });
            }
            before = Some((rx + rw, top));
        });
    }
    runs(&week, &mut |rx, rw, low, high| {
        let top = level(high) - 1.;
        out.push(Shape::Rect {
            area: [rx, top, rw.max(2.), level(low) + 1. - top],
            color: SEVEN_DAY,
        });
    });
    if five.iter().chain(&week).all(Option::is_none) {
        out.push(text(
            [px + 10., py + ph / 2. + 4., pw - 12., 20.],
            "この期間の記録はまだありません",
            12.,
            MUTED,
        ));
    }
    if let Some((cx, _, _)) = hover {
        out.push(Shape::Rect {
            area: [cx, py, 1., ph],
            color: BRIGHT,
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn point(at: i64, n: i64) -> Point {
        Point {
            at,
            five_hour: Some(n),
            seven_day: None,
        }
    }
    fn five(p: &Point) -> Option<i64> {
        p.five_hour
    }

    #[test]
    fn slices_hold_values_until_the_next_or_the_gap() {
        let points = [point(-50, 7), point(20, 10), point(40, 90)];
        let s = slices(&points, five, (0, 100), 30, 10);
        // The first value expired before the period began.
        assert_eq!(s[1], None);
        assert_eq!(s[2], Some((10, 10)));
        // Both values meet in one slice, which joins the line.
        assert_eq!(s[4], Some((10, 90)));
        assert_eq!(s[6], Some((90, 90)));
        assert_eq!(s[8], None);
        assert!(
            slices(&points, |p| p.seven_day, (0, 100), 30, 10)
                .iter()
                .all(Option::is_none)
        );
        assert!(slices(&points, five, (0, 100), 30, 0).is_empty());
    }

    #[test]
    fn value_under_the_pointer() {
        let points = [point(20, 10), point(40, 90)];
        assert_eq!(value_at(&points, 10, 30), None);
        assert_eq!(value_at(&points, 39, 30).unwrap().five_hour, Some(10));
        assert_eq!(value_at(&points, 69, 30).unwrap().five_hour, Some(90));
        assert_eq!(value_at(&points, 70, 30), None);
    }

    #[test]
    fn everything_stays_inside_the_window() {
        let rows: Vec<Row> = (0..12)
            .map(|i| Row {
                id: format!("codex{i}"),
                name: "x".into(),
                ..Row::default()
            })
            .collect();
        let now = 1_800_000_000;
        let history = rows
            .iter()
            .map(|r| {
                (
                    key(&r.id, ""),
                    vec![point(now - 9000, 0), point(now - 600, 100)],
                )
            })
            .collect();
        for count in [0, 1, 6, 7, 9, 12] {
            for size in [MIN, SIZE] {
                for days in [1, 7, 30] {
                    let shapes = scene(&View {
                        size,
                        background: [17, 23, 31],
                        rows: &rows[..count],
                        history: &history,
                        days,
                        now,
                        gap: 3600,
                        cursor: Some((size.0 - 40., 120.)),
                    });
                    for s in shapes {
                        let (Shape::Rect { area, .. } | Shape::Text { area, .. }) = s;
                        let [x, y, w, h] = area;
                        assert!(
                            x >= 0.
                                && y >= 0.
                                && w >= 0.
                                && h >= 0.
                                && x + w <= size.0 + 2.
                                && y + h <= size.1 + 1.,
                            "{count} {size:?} {days} {area:?}"
                        );
                    }
                }
            }
        }
    }

    #[test]
    fn buttons_select_periods() {
        assert_eq!(clicked((30., 20.)), Some(1));
        assert_eq!(clicked((100., 20.)), Some(7));
        assert_eq!(clicked((170., 20.)), Some(30));
        assert_eq!(clicked((170., 60.)), None);
        assert_eq!(period(&serde_json::json!(7)), 7);
        assert_eq!(period(&serde_json::json!(5)), 1);
    }
}
