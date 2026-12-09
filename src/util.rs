//! Small dependency-free helpers: base64, PRNG, number formatting, text fitting.

use unicode_width::{UnicodeWidthChar, UnicodeWidthStr};

/// Standard base64 (RFC 4648, with padding).
pub fn base64(data: &[u8]) -> String {
    const T: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut out = String::with_capacity(data.len().div_ceil(3) * 4);
    for chunk in data.chunks(3) {
        let b1 = *chunk.get(1).unwrap_or(&0) as u32;
        let b2 = *chunk.get(2).unwrap_or(&0) as u32;
        let n = (chunk[0] as u32) << 16 | b1 << 8 | b2;
        out.push(T[(n >> 18) as usize & 63] as char);
        out.push(T[(n >> 12) as usize & 63] as char);
        out.push(if chunk.len() > 1 { T[(n >> 6) as usize & 63] as char } else { '=' });
        out.push(if chunk.len() > 2 { T[n as usize & 63] as char } else { '=' });
    }
    out
}

/// xorshift64* — plenty for jitter and the demo mode.
pub struct Rng(u64);

impl Rng {
    pub fn new(seed: u64) -> Self {
        // splitmix64 finaliser: neighbouring seeds give unrelated streams
        let mut z = seed.wrapping_add(0x9E37_79B9_7F4A_7C15);
        z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
        z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
        z ^= z >> 31;
        Rng(if z == 0 { 0x2545_F491_4F6C_DD1D } else { z })
    }

    pub fn seeded() -> Self {
        let t = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.as_nanos() as u64)
            .unwrap_or(1);
        Rng::new(t ^ ((std::process::id() as u64) << 32))
    }

    pub fn next_u64(&mut self) -> u64 {
        let mut x = self.0;
        x ^= x >> 12;
        x ^= x << 25;
        x ^= x >> 27;
        self.0 = x;
        x.wrapping_mul(0x2545_F491_4F6C_DD1D)
    }

    /// Uniform in [0, 1).
    pub fn f64(&mut self) -> f64 {
        (self.next_u64() >> 11) as f64 / (1u64 << 53) as f64
    }

    pub fn range(&mut self, lo: f64, hi: f64) -> f64 {
        lo + (hi - lo) * self.f64()
    }

    pub fn pick<T: Copy>(&mut self, xs: &[T]) -> T {
        xs[(self.next_u64() % xs.len() as u64) as usize]
    }

    pub fn gauss(&mut self, mu: f64, sigma: f64) -> f64 {
        let u1 = self.f64().max(1e-12);
        let u2 = self.f64();
        mu + sigma * (-2.0 * u1.ln()).sqrt() * (std::f64::consts::TAU * u2).cos()
    }
}

/// `" 7%"`, `"100%"`, `" n/a"` — always 4 cells.
pub fn fmt_pct(frac: Option<f64>) -> String {
    match frac {
        Some(f) if f.is_finite() => format!("{:>3}%", (f.clamp(0.0, 1.0) * 100.0).round() as i64),
        _ => " n/a".to_string(),
    }
}

/// One unit for both numbers: `"70.2/79.6G"`, `"832/2016G"`, `"12.5/20.0T"`.
pub fn fmt_pair(used: f64, total: f64) -> String {
    if total.is_nan() || total <= 0.0 {
        return "n/a".into();
    }
    let (unit, f) = if total >= 10.0 * TIB {
        ("T", TIB)
    } else if total >= GIB {
        ("G", GIB)
    } else if total >= MIB {
        ("M", MIB)
    } else {
        ("K", 1024.0)
    };
    let d = if total / f < 100.0 { 1 } else { 0 };
    format!("{:.*}/{:.*}{}", d, used / f, d, total / f, unit)
}

/// `"71.9G"`, `"512M"`, `"1.2T"`.
pub fn fmt_size(n: f64) -> String {
    for (u, f) in [("T", TIB), ("G", GIB), ("M", MIB), ("K", 1024.0)] {
        if n >= f {
            let v = n / f;
            return if v < 10.0 { format!("{v:.1}{u}") } else { format!("{v:.0}{u}") };
        }
    }
    format!("{n:.0}B")
}

/// `"45s"`, `"12m"`, `"5h12m"`, `"32d"`.
pub fn fmt_dur(secs: u64) -> String {
    match secs {
        s if s < 60 => format!("{s}s"),
        s if s < 3600 => format!("{}m", s / 60),
        s if s < 86400 => format!("{}h{:02}m", s / 3600, s % 3600 / 60),
        s => format!("{}d", s / 86400),
    }
}

/// A time span rounded for labels: to 5 s below 45 s, else to the minute.
pub fn round_span(secs: u64) -> u64 {
    if secs < 45 { ((secs + 2) / 5 * 5).max(5) } else { (secs + 30) / 60 * 60 }
}

pub const MIB: f64 = 1024.0 * 1024.0;
pub const GIB: f64 = MIB * 1024.0;
pub const TIB: f64 = GIB * 1024.0;

/// Display width in terminal cells.
pub fn width(s: &str) -> usize {
    UnicodeWidthStr::width(s)
}

/// Cut `s` to at most `w` cells, ending with `ellipsis` when shortened.
pub fn truncate(s: &str, w: usize, ellipsis: &str) -> String {
    if width(s) <= w {
        return s.to_string();
    }
    if w == 0 {
        return String::new();
    }
    let ew = width(ellipsis);
    let mut out = String::new();
    let mut used = 0;
    for ch in s.chars() {
        let cw = ch.width().unwrap_or(0);
        if used + cw + ew > w {
            break;
        }
        out.push(ch);
        used += cw;
    }
    out.push_str(ellipsis);
    out
}

/// Shorten a host name in the middle, favouring the tail where node numbers
/// live: `node0123` → `n…123`, `gpu-01` → `g…-01`.
pub fn truncate_middle(s: &str, w: usize, ellipsis: &str) -> String {
    if width(s) <= w {
        return s.to_string();
    }
    let ew = width(ellipsis);
    if w <= ew {
        return truncate(s, w, "");
    }
    let room = w - ew;
    let (mut head, mut hw) = (String::new(), 0);
    for ch in s.chars() {
        let cw = ch.width().unwrap_or(0);
        if hw + cw > room / 3 {
            break;
        }
        head.push(ch);
        hw += cw;
    }
    let (mut tail, mut tw) = (Vec::new(), 0);
    for ch in s.chars().rev() {
        let cw = ch.width().unwrap_or(0);
        if tw + cw > room - hw {
            break;
        }
        tail.push(ch);
        tw += cw;
    }
    format!("{head}{ellipsis}{}", tail.iter().rev().collect::<String>())
}

/// Word-wrap into at most `max_lines` lines of `w` cells.
pub fn wrap(text: &str, w: usize, max_lines: usize, ellipsis: &str) -> Vec<String> {
    let mut lines: Vec<String> = Vec::new();
    let mut cur = String::new();
    for word in text.split_whitespace() {
        if cur.is_empty() {
            cur = word.to_string();
        } else if width(&cur) + 1 + width(word) <= w {
            cur.push(' ');
            cur.push_str(word);
        } else {
            lines.push(std::mem::take(&mut cur));
            cur = word.to_string();
        }
    }
    if !cur.is_empty() {
        lines.push(cur);
    }
    if lines.len() > max_lines && max_lines > 0 {
        lines.truncate(max_lines);
        if let Some(last) = lines.last_mut() {
            last.push(' ');
            last.push_str(ellipsis);
        }
    }
    lines.truncate(max_lines);
    lines.into_iter().map(|l| truncate(&l, w, ellipsis)).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn base64_matches_rfc4648() {
        assert_eq!(base64(b""), "");
        assert_eq!(base64(b"f"), "Zg==");
        assert_eq!(base64(b"fo"), "Zm8=");
        assert_eq!(base64(b"foo"), "Zm9v");
        assert_eq!(base64(b"foobar"), "Zm9vYmFy");
    }

    #[test]
    fn formats() {
        assert_eq!(fmt_pair(70.2 * GIB, 79.6 * GIB), "70.2/79.6G");
        assert_eq!(fmt_pair(832.0 * GIB, 2016.0 * GIB), "832/2016G");
        assert_eq!(fmt_pair(0.0, 0.0), "n/a");
        assert_eq!(fmt_pct(None), " n/a");
        assert_eq!(fmt_pct(Some(1.0)), "100%");
        assert_eq!(fmt_pct(Some(0.07)), "  7%");
        assert_eq!(fmt_dur(3 * 86400 + 5), "3d");
        assert_eq!(fmt_dur(5 * 3600 + 12 * 60), "5h12m");
        assert_eq!(fmt_size(71.9 * GIB), "72G");
    }

    #[test]
    fn text_fitting() {
        assert_eq!(truncate("gpu-01", 10, "…"), "gpu-01");
        assert_eq!(truncate("node0123", 6, "…"), "node0…");
        assert_eq!(width("宽字符"), 6);
        assert_eq!(truncate("宽字符主机", 5, "…"), "宽字…");
        assert_eq!(wrap("a bb ccc dddd", 6, 2, "…"), vec!["a bb", "ccc …"]);
        assert_eq!(truncate_middle("node0123", 5, "…"), "n…123");
        assert_eq!(truncate_middle("gpu-01", 5, "…"), "g…-01");
        assert_eq!(truncate_middle("node0123", 9, "…"), "node0123");
        assert_eq!(truncate_middle("宽字符主机", 5, "…"), "…主机");
    }
}
