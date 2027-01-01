//! Appearance settings and per-pixel compositing for a layered (UpdateLayeredWindow) widget.
//!
//! GDI renders the widget onto a solid black top-down 32-bit BGRA DIB and leaves the alpha
//! channel undefined. `Appearance::composite` ignores the incoming alpha and treats every pixel
//! as "colour drawn over black". The pixel's coverage is the brightest channel, which gives
//! premultiplied BGRA ready for `AC_SRC_ALPHA`:
//!
//! * pure black becomes the translucent background colour,
//! * bright text stays opaque (even at opacity 0),
//! * antialiased edges blend toward the background rather than toward black (no dark fringe).

use serde_json::{Map, Value};

const MAX_OPACITY: u8 = 100;
const MAX_RADIUS: u32 = 40;
const MAX_R: usize = MAX_RADIUS as usize;

const DEFAULT_RGB: [u8; 3] = [0x10, 0x18, 0x30];
const DEFAULT_OPACITY: u8 = 92;
const DEFAULT_RADIUS: u32 = 20;

const KEY_BACKGROUND: &str = "background";
const KEY_OPACITY: &str = "opacity";
const KEY_RADIUS: &str = "radius";

/// Choices offered by the widget menus.
pub const COLORS: [[u8; 3]; 4] = [[17, 23, 31], [12, 35, 62], [22, 49, 44], [54, 33, 63]];
pub const OPACITY: [u8; 6] = [100, 92, 80, 60, 35, 0];
pub const RADII: [u32; 4] = [0, 10, 20, 32];

#[derive(Clone, Copy, PartialEq, Debug)]
pub struct Appearance {
    pub rgb: [u8; 3],
    /// Background opacity in percent, 0..=100.
    pub opacity: u8,
    /// Corner radius in pixels, 0..=40.
    pub radius: u32,
}

impl Default for Appearance {
    fn default() -> Self {
        Self {
            rgb: DEFAULT_RGB,
            opacity: DEFAULT_OPACITY,
            radius: DEFAULT_RADIUS,
        }
    }
}

impl Appearance {
    /// Reads `background`, `opacity` and `radius` from the top level of `value`.
    /// Missing or invalid fields fall back to their defaults; out-of-range numbers are clamped.
    pub fn from_json(value: &Value) -> Self {
        let mut out = Self::default();
        let Some(obj) = value.as_object() else {
            return out;
        };
        if let Some(rgb) = obj
            .get(KEY_BACKGROUND)
            .and_then(Value::as_str)
            .and_then(parse_hex_rgb)
        {
            out.rgb = rgb;
        }
        if let Some(v) = obj
            .get(KEY_OPACITY)
            .and_then(|v| number_clamped(v, MAX_OPACITY as u32))
        {
            out.opacity = v as u8;
        }
        if let Some(v) = obj
            .get(KEY_RADIUS)
            .and_then(|v| number_clamped(v, MAX_RADIUS))
        {
            out.radius = v;
        }
        out
    }

    /// Merges the appearance into `value`, preserving unrelated keys.
    /// A non-object `value` is replaced by a fresh object.
    pub fn write(&self, value: &mut Value) {
        if !value.is_object() {
            *value = Value::Object(Map::new());
        }
        let a = self.clamped();
        if let Some(map) = value.as_object_mut() {
            map.insert(
                KEY_BACKGROUND.to_string(),
                Value::String(format!("#{:02X}{:02X}{:02X}", a.rgb[0], a.rgb[1], a.rgb[2])),
            );
            map.insert(KEY_OPACITY.to_string(), Value::from(u64::from(a.opacity)));
            map.insert(KEY_RADIUS.to_string(), Value::from(u64::from(a.radius)));
        }
    }

    /// Returns a copy with opacity and radius forced into their valid ranges.
    pub fn clamped(&self) -> Self {
        Self {
            rgb: self.rgb,
            opacity: self.opacity.min(MAX_OPACITY),
            radius: self.radius.min(MAX_RADIUS),
        }
    }

    /// Converts a GDI-rendered top-down BGRA buffer (black background) in place into
    /// premultiplied BGRA with the translucent rounded background applied.
    ///
    /// Buffers that are too short for `width * height * 4` bytes are left untouched.
    pub fn composite(&self, data: &mut [u8], width: usize, height: usize) {
        let Some(len) = width.checked_mul(height).and_then(|p| p.checked_mul(4)) else {
            return;
        };
        if len == 0 || data.len() < len {
            return;
        }
        let data = &mut data[..len];
        let a = self.clamped();

        let a_max = (u32::from(a.opacity) * 255 + 50) / 100;
        let bg_bgr = [
            u32::from(a.rgb[2]),
            u32::from(a.rgb[1]),
            u32::from(a.rgb[0]),
        ];
        let bg_pm = [
            div255(bg_bgr[0] * a_max),
            div255(bg_bgr[1] * a_max),
            div255(bg_bgr[2] * a_max),
        ];
        let solid = [bg_pm[0] as u8, bg_pm[1] as u8, bg_pm[2] as u8, a_max as u8];
        let ctx = Ctx {
            bg_bgr,
            bg_pm,
            a_max,
            solid,
        };

        let r = (a.radius as usize).min(width / 2).min(height / 2);
        let table = corner_table(r);
        let stride = width * 4;

        for (y, row) in data.chunks_exact_mut(stride).enumerate() {
            let ty = if y < r {
                Some(y)
            } else if y >= height - r {
                Some(height - 1 - y)
            } else {
                None
            };
            match ty {
                None => fill_span(row, &ctx),
                Some(ty) => {
                    let trow = &table[ty * r..ty * r + r];
                    let (left, rest) = row.split_at_mut(r * 4);
                    let (mid, right) = rest.split_at_mut((width - 2 * r) * 4);
                    for (px, &m) in left.chunks_exact_mut(4).zip(trow.iter()) {
                        masked_pixel(px, u32::from(m), &ctx);
                    }
                    fill_span(mid, &ctx);
                    for (px, &m) in right.chunks_exact_mut(4).zip(trow.iter().rev()) {
                        masked_pixel(px, u32::from(m), &ctx);
                    }
                }
            }
        }
    }
}

/// Precomputed per-call constants (all channel arrays in B, G, R order).
struct Ctx {
    bg_bgr: [u32; 3],
    /// Background premultiplied by full-coverage opacity.
    bg_pm: [u32; 3],
    /// Background alpha at full mask coverage (0..=255).
    a_max: u32,
    /// Output for a black pixel at full mask coverage.
    solid: [u8; 4],
}

/// Rounded x/255 for x <= 65025.
#[inline(always)]
fn div255(x: u32) -> u32 {
    let t = x + 128;
    (t + (t >> 8)) >> 8
}

/// Composites a premultiplied foreground `c` (coverage = brightest channel) over the
/// premultiplied background `(bg_pm, bg_a)`.
#[inline(always)]
fn compose(px: &mut [u8], c: [u32; 3], bg_a: u32, bg_pm: [u32; 3]) {
    let alpha = c[0].max(c[1]).max(c[2]);
    let inv = 255 - alpha;
    px[0] = (c[0] + div255(bg_pm[0] * inv)) as u8;
    px[1] = (c[1] + div255(bg_pm[1] * inv)) as u8;
    px[2] = (c[2] + div255(bg_pm[2] * inv)) as u8;
    px[3] = (alpha + div255(bg_a * inv)) as u8;
}

/// Processes a run of pixels with full mask coverage, skipping black runs quickly.
fn fill_span(span: &mut [u8], ctx: &Ctx) {
    const BLACK2: u64 = 0x00FF_FFFF_00FF_FFFF;
    let s = ctx.solid;
    let mut pairs = span.chunks_exact_mut(8);
    for chunk in &mut pairs {
        let mut buf = [0u8; 8];
        buf.copy_from_slice(chunk);
        if u64::from_le_bytes(buf) & BLACK2 == 0 {
            chunk[..4].copy_from_slice(&s);
            chunk[4..].copy_from_slice(&s);
        } else {
            for px in chunk.chunks_exact_mut(4) {
                full_pixel(px, ctx);
            }
        }
    }
    for px in pairs.into_remainder().chunks_exact_mut(4) {
        full_pixel(px, ctx);
    }
}

#[inline(always)]
fn full_pixel(px: &mut [u8], ctx: &Ctx) {
    if px[0] | px[1] | px[2] == 0 {
        px[..4].copy_from_slice(&ctx.solid);
    } else {
        let c = [u32::from(px[0]), u32::from(px[1]), u32::from(px[2])];
        compose(px, c, ctx.a_max, ctx.bg_pm);
    }
}

/// Processes a corner pixel with mask coverage `m` (0..=255); the mask clips both
/// the background and the foreground.
fn masked_pixel(px: &mut [u8], m: u32, ctx: &Ctx) {
    if m == 0 {
        px[..4].copy_from_slice(&[0; 4]);
        return;
    }
    if m == 255 {
        full_pixel(px, ctx);
        return;
    }
    let c = [
        div255(u32::from(px[0]) * m),
        div255(u32::from(px[1]) * m),
        div255(u32::from(px[2]) * m),
    ];
    let bg_a = div255(ctx.a_max * m);
    let bg_pm = [
        div255(ctx.bg_bgr[0] * bg_a),
        div255(ctx.bg_bgr[1] * bg_a),
        div255(ctx.bg_bgr[2] * bg_a),
    ];
    compose(px, c, bg_a, bg_pm);
}

/// Builds the top-left corner coverage table (`r * r`, row-major). Other corners mirror it.
/// `sqrt` is only evaluated for pixels in the 1px antialiasing band.
fn corner_table(r: usize) -> [u8; MAX_R * MAX_R] {
    let mut table = [0u8; MAX_R * MAX_R];
    if r == 0 {
        return table;
    }
    let rf = r as f32;
    let inner = (rf - 0.5) * (rf - 0.5);
    let outer = (rf + 0.5) * (rf + 0.5);
    for ty in 0..r {
        let dy = rf - (ty as f32 + 0.5);
        for tx in 0..r {
            let dx = rf - (tx as f32 + 0.5);
            let d2 = dx * dx + dy * dy;
            table[ty * r + tx] = if d2 <= inner {
                255
            } else if d2 >= outer {
                0
            } else {
                let cov = rf + 0.5 - d2.sqrt();
                (cov.clamp(0.0, 1.0) * 255.0 + 0.5) as u8
            };
        }
    }
    table
}

/// Parses strictly `#RRGGBB` (surrounding whitespace tolerated).
fn parse_hex_rgb(s: &str) -> Option<[u8; 3]> {
    let b = s.trim().as_bytes();
    if b.len() != 7 || b[0] != b'#' {
        return None;
    }
    let mut out = [0u8; 3];
    for (i, o) in out.iter_mut().enumerate() {
        let hi = hex_val(b[1 + i * 2])?;
        let lo = hex_val(b[2 + i * 2])?;
        *o = (hi << 4) | lo;
    }
    Some(out)
}

#[inline]
fn hex_val(c: u8) -> Option<u8> {
    match c {
        b'0'..=b'9' => Some(c - b'0'),
        b'a'..=b'f' => Some(c - b'a' + 10),
        b'A'..=b'F' => Some(c - b'A' + 10),
        _ => None,
    }
}

/// Accepts any finite JSON number, rounds it and clamps it to `0..=max`.
fn number_clamped(v: &Value, max: u32) -> Option<u32> {
    let n = v.as_f64()?;
    if !n.is_finite() {
        return None;
    }
    Some(n.round().clamp(0.0, f64::from(max)) as u32)
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn px(data: &[u8], w: usize, x: usize, y: usize) -> [u8; 4] {
        let i = (y * w + x) * 4;
        [data[i], data[i + 1], data[i + 2], data[i + 3]]
    }

    fn black(w: usize, h: usize, alpha: u8) -> Vec<u8> {
        let mut v = vec![0u8; w * h * 4];
        for p in v.chunks_exact_mut(4) {
            p[3] = alpha;
        }
        v
    }

    fn app(rgb: [u8; 3], opacity: u8, radius: u32) -> Appearance {
        Appearance {
            rgb,
            opacity,
            radius,
        }
    }

    #[test]
    fn default_values() {
        let a = Appearance::default();
        assert_eq!(a.rgb, DEFAULT_RGB);
        assert_eq!(a.opacity, 92);
        assert_eq!(a.radius, 20);
        assert_eq!(Appearance::from_json(&json!({})), a);
    }

    #[test]
    fn from_json_valid() {
        let a = Appearance::from_json(&json!({
            "background": "#12aBcd", "opacity": 55, "radius": 10, "other": 1
        }));
        assert_eq!(a, app([0x12, 0xAB, 0xCD], 55, 10));
    }

    #[test]
    fn from_json_invalid_colors_fall_back() {
        for bad in [
            "#12345",
            "12345678",
            "#GGGGGG",
            "#1234567",
            "#1234\u{e9}",
            "",
            "#",
            "red",
        ] {
            let a = Appearance::from_json(&json!({ "background": bad }));
            assert_eq!(a.rgb, DEFAULT_RGB, "input {bad:?}");
        }
        assert_eq!(
            Appearance::from_json(&json!({ "background": 5 })).rgb,
            DEFAULT_RGB
        );
        assert_eq!(
            Appearance::from_json(&json!({ "background": "  #010203 " })).rgb,
            [1, 2, 3]
        );
    }

    #[test]
    fn from_json_numbers_clamped_or_default() {
        let a = Appearance::from_json(&json!({ "opacity": 150, "radius": 1000 }));
        assert_eq!((a.opacity, a.radius), (100, 40));
        let a = Appearance::from_json(&json!({ "opacity": -5, "radius": -1 }));
        assert_eq!((a.opacity, a.radius), (0, 0));
        let a = Appearance::from_json(&json!({ "opacity": 55.5, "radius": 7.4 }));
        assert_eq!((a.opacity, a.radius), (56, 7));
        let a = Appearance::from_json(&json!({ "opacity": "50", "radius": null }));
        assert_eq!((a.opacity, a.radius), (DEFAULT_OPACITY, DEFAULT_RADIUS));
        let a = Appearance::from_json(&json!({ "opacity": u64::MAX }));
        assert_eq!(a.opacity, 100);
    }

    #[test]
    fn from_json_non_object() {
        for v in [json!(null), json!(3), json!("x"), json!([1, 2])] {
            assert_eq!(Appearance::from_json(&v), Appearance::default());
        }
    }

    #[test]
    fn write_preserves_unrelated_keys() {
        let mut v = json!({ "x": 1, "nested": { "a": [1, 2] }, "opacity": 3 });
        app([255, 0, 16], 40, 12).write(&mut v);
        assert_eq!(v["x"], json!(1));
        assert_eq!(v["nested"], json!({ "a": [1, 2] }));
        assert_eq!(v["background"], json!("#FF0010"));
        assert_eq!(v["opacity"], json!(40));
        assert_eq!(v["radius"], json!(12));
    }

    #[test]
    fn write_replaces_non_object_and_roundtrips() {
        let a = app([1, 2, 3], 77, 33);
        for mut v in [json!(null), json!(5), json!([1])] {
            a.write(&mut v);
            assert_eq!(Appearance::from_json(&v), a);
        }
    }

    #[test]
    fn write_clamps_out_of_range_fields() {
        let mut v = json!({});
        app([0, 0, 0], 200, 999).write(&mut v);
        assert_eq!(v["opacity"], json!(100));
        assert_eq!(v["radius"], json!(40));
    }

    #[test]
    fn mask_corners_and_symmetry() {
        let (w, h) = (100, 60);
        let mut d = black(w, h, 0);
        app([10, 20, 30], 100, 20).composite(&mut d, w, h);
        assert_eq!(px(&d, w, 0, 0)[3], 0);
        assert_eq!(px(&d, w, w / 2, h / 2)[3], 255);
        assert_eq!(px(&d, w, w / 2, 0)[3], 255);
        assert_eq!(px(&d, w, 0, h / 2)[3], 255);
        for y in 0..20 {
            for x in 0..20 {
                let a = px(&d, w, x, y);
                assert_eq!(a, px(&d, w, w - 1 - x, y));
                assert_eq!(a, px(&d, w, x, h - 1 - y));
                assert_eq!(a, px(&d, w, w - 1 - x, h - 1 - y));
            }
        }
    }

    #[test]
    fn mask_is_antialiased_and_monotonic() {
        let (w, h) = (80, 80);
        let mut d = black(w, h, 0);
        app([200, 200, 200], 100, 20).composite(&mut d, w, h);
        let diag: Vec<u8> = (0..20).map(|i| px(&d, w, i, i)[3]).collect();
        assert!(diag.windows(2).all(|p| p[0] <= p[1]), "{diag:?}");
        let partial = (0..20)
            .flat_map(|y| (0..20).map(move |x| (x, y)))
            .filter(|&(x, y)| {
                let a = px(&d, w, x, y)[3];
                a > 0 && a < 255
            })
            .count();
        assert!(partial > 0);
        assert!(
            partial < 80,
            "AA band should be about 1px wide, got {partial}"
        );
    }

    #[test]
    fn black_becomes_premultiplied_background() {
        let (w, h) = (16, 16);
        let mut d = black(w, h, 0xAB);
        app([200, 100, 50], 50, 0).composite(&mut d, w, h);
        // a = round(50 * 255 / 100) = 128; premult = div255(c * 128)
        let p = px(&d, w, 8, 8);
        assert_eq!(p, [25, 50, 100, 128]);
        assert!(d.chunks_exact(4).all(|q| q == p));
    }

    #[test]
    fn fully_transparent_background() {
        let (w, h) = (24, 24);
        let mut d = black(w, h, 0xFF);
        let i = (5 * w + 5) * 4;
        d[i..i + 4].copy_from_slice(&[255, 255, 255, 0]);
        let j = (6 * w + 6) * 4;
        d[j..j + 4].copy_from_slice(&[0, 0, 255, 0]);
        let k = (7 * w + 7) * 4;
        d[k..k + 4].copy_from_slice(&[0, 0, 128, 0]);
        app([10, 20, 30], 0, 8).composite(&mut d, w, h);
        assert_eq!(px(&d, w, 5, 5), [255, 255, 255, 255]);
        assert_eq!(px(&d, w, 6, 6), [0, 0, 255, 255]);
        assert_eq!(px(&d, w, 7, 7), [0, 0, 128, 128]);
        assert_eq!(px(&d, w, 12, 12), [0, 0, 0, 0]);
        assert_eq!(px(&d, w, 0, 0), [0, 0, 0, 0]);
    }

    #[test]
    fn premultiplied_invariant_holds() {
        let (w, h) = (64, 64);
        for &op in &[0u8, 1, 33, 50, 92, 100] {
            for &rad in &[0u32, 5, 20, 40] {
                let mut d = vec![0u8; w * h * 4];
                for (i, p) in d.chunks_exact_mut(4).enumerate() {
                    if i % 3 != 0 {
                        p[0] = (i * 37) as u8;
                        p[1] = (i * 91) as u8;
                        p[2] = (i * 53) as u8;
                    }
                    p[3] = (i * 7) as u8; // garbage alpha must be ignored
                }
                app([255, 255, 255], op, rad).composite(&mut d, w, h);
                for p in d.chunks_exact(4) {
                    assert!(
                        p[0] <= p[3] && p[1] <= p[3] && p[2] <= p[3],
                        "{p:?} op={op} r={rad}"
                    );
                }
            }
        }
    }

    #[test]
    fn edges_blend_toward_background_without_dark_fringe() {
        let (w, h) = (4, 1);
        let bg = [0x20u8, 0x40, 0x80];
        let mut prev = 0u8;
        for g in 0..=255u8 {
            let mut d = black(w, h, 0);
            d[0..4].copy_from_slice(&[g, g, g, 0]);
            app(bg, 100, 0).composite(&mut d, w, h);
            let p = px(&d, w, 0, 0);
            assert_eq!(p[3], 255);
            assert!(
                p[0] >= g && p[1] >= g && p[2] >= g,
                "darker than source at {g}"
            );
            assert!(p[0] >= prev, "non-monotonic at {g}");
            prev = p[0];
        }
    }

    #[test]
    fn masked_foreground_is_clipped_in_corner() {
        let (w, h) = (40, 40);
        let mut d = black(w, h, 0);
        d[0..4].copy_from_slice(&[255, 255, 255, 0]);
        app([0, 0, 0], 100, 20).composite(&mut d, w, h);
        assert_eq!(px(&d, w, 0, 0), [0, 0, 0, 0]);
    }

    #[test]
    fn edge_cases_do_not_panic() {
        let a = app([1, 2, 3], 80, 40);
        let mut empty: [u8; 0] = [];
        a.composite(&mut empty, 0, 0);
        a.composite(&mut empty, 10, 0);

        let mut short = vec![9u8; 15];
        a.composite(&mut short, 2, 2);
        assert!(short.iter().all(|&b| b == 9));

        a.composite(&mut short, usize::MAX, 2);
        assert!(short.iter().all(|&b| b == 9));

        let mut one = black(1, 1, 0);
        a.composite(&mut one, 1, 1);
        assert_eq!(one[3], 204); // no corner mask; 80% opacity

        for (w, h) in [(2, 2), (3, 7), (7, 3), (41, 5), (81, 81)] {
            let mut d = black(w, h, 0);
            a.composite(&mut d, w, h);
            assert_eq!(d.len(), w * h * 4);
        }

        // Oversized buffer: trailing bytes are untouched.
        let mut big = vec![0x55u8; 4 * 4 * 4 + 8];
        for p in big[..64].chunks_exact_mut(4) {
            p[..3].fill(0);
        }
        app([9, 9, 9], 100, 0).composite(&mut big, 4, 4);
        assert!(big[64..].iter().all(|&b| b == 0x55));
    }

    #[test]
    fn out_of_range_fields_are_clamped_when_compositing() {
        let mut d = black(8, 8, 0);
        app([255, 255, 255], 250, 9999).composite(&mut d, 8, 8);
        assert_eq!(px(&d, 8, 4, 4), [255, 255, 255, 255]);
    }

    #[test]
    fn radius_larger_than_half_size_is_limited() {
        let (w, h) = (10, 30);
        let mut d = black(w, h, 0);
        app([50, 60, 70], 100, 40).composite(&mut d, w, h);
        assert_eq!(px(&d, w, 0, 0)[3], 0);
        assert_eq!(px(&d, w, 5, 15)[3], 255);
    }

    #[test]
    fn solid_run_and_odd_widths_agree() {
        // Fast 2-pixel path and scalar remainder must produce identical output.
        let a = app([30, 60, 90], 60, 0);
        for w in [1usize, 2, 3, 4, 5, 9] {
            let mut d = black(w, 2, 0x77);
            let n = d.len();
            d[n - 4..].copy_from_slice(&[200, 100, 50, 0]);
            a.composite(&mut d, w, 2);
            let bgp = px(&d, w, 0, 0);
            for x in 0..w {
                assert_eq!(px(&d, w, x, 0), bgp);
            }
            assert_ne!(px(&d, w, w - 1, 1), bgp);
        }
    }
}

#[test]
#[ignore]
fn benchmark_composite() {
    let mut pixels = vec![0u8; 640 * 480 * 4];
    let theme = Appearance::default();
    let start = std::time::Instant::now();
    for _ in 0..100 {
        theme.composite(std::hint::black_box(&mut pixels), 640, 480);
    }
    eprintln!("640x480 ms/frame {}", start.elapsed().as_secs_f64() * 10.);
}
