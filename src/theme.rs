//! Palette, gradients, glyphs and terminal colour-capability handling.
//! Colours are kept as RGB (bars blend them) and converted per terminal mode.

use crate::model::Status;
use ratatui::style::{Color, Modifier, Style};
use std::time::Instant;

pub type Rgb = (u8, u8, u8);

pub mod pal {
    use super::Rgb;
    pub const FG: Rgb = (192, 202, 245);
    pub const MUTED: Rgb = (130, 139, 184);
    pub const FAINT: Rgb = (86, 95, 137);
    pub const BORDER: Rgb = (59, 66, 97);
    pub const ACCENT: Rgb = (122, 162, 247);
    pub const PURPLE: Rgb = (187, 154, 247);
    pub const TEAL: Rgb = (115, 218, 202);
    pub const GREEN: Rgb = (158, 206, 106);
    pub const YELLOW: Rgb = (224, 175, 104);
    pub const RED: Rgb = (247, 118, 142);
    pub const TRACK: Rgb = (45, 50, 74);
    pub const PANEL: Rgb = (30, 33, 50);
    pub const INK: Rgb = (22, 22, 30);
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ColorMode {
    True,
    C256,
    C16,
    Mono,
}

/// `auto` looks at NO_COLOR, COLORTERM and TERM.
pub fn detect_mode(choice: &str) -> ColorMode {
    match choice {
        "truecolor" | "24bit" => return ColorMode::True,
        "256" => return ColorMode::C256,
        "16" => return ColorMode::C16,
        "none" | "mono" => return ColorMode::Mono,
        _ => {}
    }
    if std::env::var_os("NO_COLOR").is_some_and(|v| !v.is_empty()) {
        return ColorMode::Mono;
    }
    let term = std::env::var("TERM").unwrap_or_default().to_ascii_lowercase();
    let ct = std::env::var("COLORTERM").unwrap_or_default().to_ascii_lowercase();
    if ct == "truecolor"
        || ct == "24bit"
        || ["truecolor", "24bit", "direct", "kitty", "alacritty", "wezterm", "foot"].iter().any(|t| term.contains(t))
    {
        ColorMode::True
    } else if term.contains("256") {
        ColorMode::C256
    } else if term.is_empty() || term == "dumb" {
        ColorMode::Mono
    } else {
        ColorMode::C16
    }
}

pub fn rgb256((r, g, b): Rgb) -> u8 {
    let q = |v: u8| -> u8 {
        if v < 48 {
            0
        } else if v < 115 {
            1
        } else {
            (v - 35) / 40
        }
    };
    const LV: [i32; 6] = [0, 95, 135, 175, 215, 255];
    let (ri, gi, bi) = (q(r), q(g), q(b));
    let (r, g, b) = (r as i32, g as i32, b as i32);
    let dc = (r - LV[ri as usize]).pow(2) + (g - LV[gi as usize]).pow(2) + (b - LV[bi as usize]).pow(2);
    let k = ((((r + g + b) as f64 / 3.0 - 8.0) / 10.0).round()).clamp(0.0, 23.0) as i32;
    let gv = 8 + 10 * k;
    let dg = (r - gv).pow(2) + (g - gv).pow(2) + (b - gv).pow(2);
    if dc <= dg { 16 + 36 * ri + 6 * gi + bi } else { 232 + k as u8 }
}

pub fn rgb16((r, g, b): Rgb) -> Color {
    let (mx, mn) = (r.max(g).max(b) as f64, r.min(g).min(b) as f64);
    if mx - mn < 36.0 {
        return match mx as u8 {
            0..=49 => Color::Black,
            50..=139 => Color::DarkGray,
            140..=214 => Color::Gray,
            _ => Color::White,
        };
    }
    let (rf, gf, bf, d) = (r as f64, g as f64, b as f64, mx - mn);
    let h = if mx == rf {
        (60.0 * (gf - bf) / d).rem_euclid(360.0)
    } else if mx == gf {
        60.0 * (bf - rf) / d + 120.0
    } else {
        60.0 * (rf - gf) / d + 240.0
    };
    let bright = mx > 200.0;
    match h {
        h if !(20.0..330.0).contains(&h) => {
            if bright {
                Color::LightRed
            } else {
                Color::Red
            }
        }
        h if h < 75.0 => {
            if bright {
                Color::LightYellow
            } else {
                Color::Yellow
            }
        }
        h if h < 165.0 => {
            if bright {
                Color::LightGreen
            } else {
                Color::Green
            }
        }
        h if h < 195.0 => {
            if bright {
                Color::LightCyan
            } else {
                Color::Cyan
            }
        }
        h if h < 255.0 => {
            if bright {
                Color::LightBlue
            } else {
                Color::Blue
            }
        }
        _ => {
            if bright {
                Color::LightMagenta
            } else {
                Color::Magenta
            }
        }
    }
}

pub struct Gradient {
    lut: Vec<Rgb>,
}

impl Gradient {
    pub fn new(stops: &[(f64, Rgb)]) -> Self {
        let n = 65;
        let lut = (0..n)
            .map(|i| {
                let t = i as f64 / (n - 1) as f64;
                let k = stops.windows(2).position(|w| t <= w[1].0).unwrap_or(stops.len() - 2);
                let ((t0, c0), (t1, c1)) = (stops[k], stops[k + 1]);
                let f = if t1 > t0 { ((t - t0) / (t1 - t0)).clamp(0.0, 1.0) } else { 0.0 };
                let l = |a: u8, b: u8| (a as f64 + (b as f64 - a as f64) * f).round() as u8;
                (l(c0.0, c1.0), l(c0.1, c1.1), l(c0.2, c1.2))
            })
            .collect();
        Gradient { lut }
    }

    pub fn at(&self, t: f64) -> Rgb {
        if t.is_nan() || t <= 0.0 {
            return self.lut[0];
        }
        let i = ((t.min(1.0)) * (self.lut.len() - 1) as f64).round() as usize;
        self.lut[i]
    }
}

pub struct Glyphs {
    pub bar: &'static str,
    pub bar_empty: &'static str,
    pub spark: [&'static str; 9],
    /// tl, tr, bl, br, horizontal, vertical, tee-left, tee-right
    pub boxc: [&'static str; 8],
    pub up: &'static str,
    pub stale: &'static str,
    pub down: &'static str,
    pub spin: &'static [&'static str],
    pub cross: &'static str,
    pub warn: &'static str,
    pub deg: &'static str,
    pub times: &'static str,
    pub dot: &'static str,
    pub sel: &'static str,
    pub ellipsis: &'static str,
    pub vsep: &'static str,
    pub arrows: &'static str,
}

const UNICODE: Glyphs = Glyphs {
    bar: "▆",
    bar_empty: "▆",
    spark: [" ", "▁", "▂", "▃", "▄", "▅", "▆", "▇", "█"],
    boxc: ["╭", "╮", "╰", "╯", "─", "│", "├", "┤"],
    up: "●",
    stale: "◐",
    down: "✗",
    spin: &["⠋", "⠙", "⠹", "⠸", "⠼", "⠴", "⠦", "⠧", "⠇", "⠏"],
    cross: "✗",
    warn: "▲",
    deg: "°",
    times: "×",
    dot: "·",
    sel: "▌",
    ellipsis: "…",
    vsep: "│",
    arrows: "←↑↓→",
};

const ASCII: Glyphs = Glyphs {
    bar: "#",
    bar_empty: ".",
    spark: [" ", ".", ",", ":", ";", "=", "+", "*", "#"],
    boxc: ["+", "+", "+", "+", "-", "|", "+", "+"],
    up: "*",
    stale: "~",
    down: "x",
    spin: &["|", "/", "-", "\\"],
    cross: "x",
    warn: "!",
    deg: "C",
    times: "x",
    dot: "-",
    sel: ">",
    ellipsis: "~",
    vsep: "|",
    arrows: "arrows",
};

/// Distinct line colours for per-GPU series (cycled beyond eight), as in nvtop's legend.
pub const SERIES: [Rgb; 8] = [
    (122, 162, 247),
    (158, 206, 106),
    (255, 158, 100),
    (187, 154, 247),
    (125, 207, 255),
    (224, 175, 104),
    (247, 118, 142),
    (115, 218, 202),
];

pub fn series(i: usize) -> Rgb {
    SERIES[i % SERIES.len()]
}

/// Single-row glyphs stop at 3/4 height like the bars, so rows never merge.
pub const ROW_LEVELS: f64 = 6.0;

pub struct Theme {
    pub mode: ColorMode,
    pub ascii: bool,
    pub g: &'static Glyphs,
    /// compute load: teal → green → amber → red
    pub heat: Gradient,
    /// capacity: blue → purple → red
    pub cool: Gradient,
    /// blend the last bar cell (sub-cell precision) — needs ≥256 colours
    pub blend: bool,
    pub bar_empty: &'static str,
    started: Instant,
}

impl Theme {
    pub fn new(mode: ColorMode, ascii: bool) -> Self {
        Theme {
            mode,
            ascii,
            g: if ascii { &ASCII } else { &UNICODE },
            heat: Gradient::new(&[(0.0, pal::TEAL), (0.45, pal::GREEN), (0.75, pal::YELLOW), (1.0, pal::RED)]),
            cool: Gradient::new(&[(0.0, pal::ACCENT), (0.6, pal::PURPLE), (1.0, pal::RED)]),
            blend: !ascii && matches!(mode, ColorMode::True | ColorMode::C256),
            bar_empty: if ascii {
                "."
            } else if mode == ColorMode::Mono {
                "·"
            } else {
                "▆"
            },
            started: Instant::now(),
        }
    }

    pub fn c(&self, rgb: Rgb) -> Color {
        match self.mode {
            ColorMode::True => Color::Rgb(rgb.0, rgb.1, rgb.2),
            ColorMode::C256 => Color::Indexed(rgb256(rgb)),
            ColorMode::C16 => rgb16(rgb),
            ColorMode::Mono => Color::Reset,
        }
    }

    pub fn fg(&self, rgb: Rgb) -> Style {
        Style::new().fg(self.c(rgb))
    }

    pub fn bold(&self, rgb: Rgb) -> Style {
        Style::new().fg(self.c(rgb)).add_modifier(Modifier::BOLD)
    }

    /// Panel background (header/footer/help) — only where it renders well.
    pub fn panel(&self) -> Option<Color> {
        matches!(self.mode, ColorMode::True | ColorMode::C256).then(|| self.c(pal::PANEL))
    }

    pub fn on_panel(&self, st: Style) -> Style {
        match self.panel() {
            Some(bg) => st.bg(bg),
            None => st,
        }
    }

    pub fn status_rgb(&self, st: Status) -> Rgb {
        match st {
            Status::Up => pal::GREEN,
            Status::Stale(_) => pal::YELLOW,
            Status::Connecting(_) => pal::ACCENT,
            Status::Down(_) => pal::RED,
        }
    }

    pub fn status_icon(&self, st: Status) -> &'static str {
        match st {
            Status::Up => self.g.up,
            Status::Stale(_) => self.g.stale,
            Status::Down(_) => self.g.down,
            Status::Connecting(_) => {
                let i = (self.started.elapsed().as_millis() / 125) as usize % self.g.spin.len();
                self.g.spin[i]
            }
        }
    }

    pub fn temp_style(&self, t: Option<f64>) -> Style {
        match t {
            None => self.fg(pal::FAINT),
            Some(t) if t >= 85.0 => self.bold(pal::RED),
            Some(t) if t >= 75.0 => self.fg(pal::YELLOW),
            Some(_) => self.fg(pal::MUTED),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn colour_mapping() {
        assert_eq!(rgb256((0, 0, 0)), 16);
        assert_eq!(rgb256((255, 255, 255)), 231);
        assert_eq!(rgb16(pal::GREEN), Color::LightGreen);
        assert_eq!(rgb16(pal::RED), Color::LightRed);
        assert_eq!(rgb16(pal::YELLOW), Color::LightYellow);
        let g = Gradient::new(&[(0.0, (0, 0, 0)), (1.0, (200, 100, 0))]);
        assert_eq!(g.at(0.0), (0, 0, 0));
        assert_eq!(g.at(1.0), (200, 100, 0));
        assert_eq!(g.at(f64::NAN), (0, 0, 0));
    }
}
