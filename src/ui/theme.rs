//! Palette, gradients, glyphs and terminal colour-capability handling.
//! Colours are kept as RGB (bars blend them) and converted per terminal mode.

use crate::data::config::ThemeConfig;
use crate::data::model::Status;
use ratatui::style::{Color, Modifier, Style};
use std::time::Instant;

pub type Rgb = (u8, u8, u8);

/// Every colour the UI uses, by role.  Renderers never name a colour directly,
/// so a different look is a different `Palette` (a preset, or `[theme]` overrides
/// in config.toml) — no code changes.
#[derive(Clone, Debug, PartialEq)]
pub struct Palette {
    /// primary text
    pub text: Rgb,
    /// secondary text: units, labels of values
    pub muted: Rgb,
    /// tertiary text: placeholders, hints
    pub faint: Rgb,
    pub border: Rgb,
    /// metric labels, selection, title pill
    pub accent: Rgb,
    /// up, idle GPU, running process
    pub ok: Rgb,
    /// stale, warnings
    pub warn: Rgb,
    /// offline, errors
    pub err: Rgb,
    /// VRAM figures in the process list
    pub vram: Rgb,
    /// empty part of bars
    pub track: Rgb,
    /// header / footer / help background
    pub panel: Rgb,
    /// text on accent backgrounds
    pub ink: Rgb,
    /// gauge gradient for load (CPU, GPU): (position 0‥1, colour)
    pub load: Vec<(f64, Rgb)>,
    /// gauge gradient for capacity (MEM, SHM, VRAM)
    pub capacity: Vec<(f64, Rgb)>,
    /// one colour per GPU in history charts (cycled)
    pub series: Vec<Rgb>,
}

impl Palette {
    /// Tokyo-Night-like colours for dark terminals (the default).
    pub fn dark() -> Self {
        Palette {
            text: (192, 202, 245),
            muted: (130, 139, 184),
            faint: (86, 95, 137),
            border: (59, 66, 97),
            accent: (122, 162, 247),
            ok: (158, 206, 106),
            warn: (224, 175, 104),
            err: (247, 118, 142),
            vram: (187, 154, 247),
            track: (45, 50, 74),
            panel: (30, 33, 50),
            ink: (22, 22, 30),
            load: vec![
                (0.0, (115, 218, 202)),
                (0.45, (158, 206, 106)),
                (0.75, (224, 175, 104)),
                (1.0, (247, 118, 142)),
            ],
            capacity: vec![(0.0, (122, 162, 247)), (0.6, (187, 154, 247)), (1.0, (247, 118, 142))],
            series: vec![
                (122, 162, 247),
                (158, 206, 106),
                (255, 158, 100),
                (187, 154, 247),
                (125, 207, 255),
                (224, 175, 104),
                (247, 118, 142),
                (115, 218, 202),
            ],
        }
    }

    /// Darker inks for light terminal backgrounds.
    pub fn light() -> Self {
        Palette {
            text: (40, 44, 64),
            muted: (88, 96, 128),
            faint: (140, 146, 170),
            border: (190, 194, 214),
            accent: (46, 110, 220),
            ok: (40, 130, 60),
            warn: (176, 110, 0),
            err: (196, 40, 72),
            vram: (120, 70, 200),
            track: (222, 225, 236),
            panel: (233, 235, 243),
            ink: (255, 255, 255),
            load: vec![(0.0, (20, 140, 130)), (0.45, (70, 150, 40)), (0.75, (200, 130, 0)), (1.0, (200, 40, 70))],
            capacity: vec![(0.0, (46, 110, 220)), (0.6, (130, 80, 210)), (1.0, (200, 40, 70))],
            series: vec![
                (46, 110, 220),
                (40, 140, 60),
                (210, 110, 30),
                (130, 80, 210),
                (0, 140, 170),
                (176, 130, 0),
                (200, 40, 90),
                (20, 140, 130),
            ],
        }
    }

    pub fn preset(name: &str) -> Option<Self> {
        match name {
            "dark" => Some(Self::dark()),
            "light" => Some(Self::light()),
            _ => None,
        }
    }

    /// Preset plus `[theme]` overrides from the config file.
    pub fn from_config(t: &ThemeConfig) -> Result<Self, String> {
        let name = t.preset.as_deref().unwrap_or("dark");
        let mut p = Self::preset(name).ok_or_else(|| format!("unknown theme preset {name:?} (dark, light)"))?;
        for (slot, value) in [
            (&mut p.text, &t.text),
            (&mut p.muted, &t.muted),
            (&mut p.faint, &t.faint),
            (&mut p.border, &t.border),
            (&mut p.accent, &t.accent),
            (&mut p.ok, &t.ok),
            (&mut p.warn, &t.warn),
            (&mut p.err, &t.err),
            (&mut p.vram, &t.vram),
            (&mut p.track, &t.track),
            (&mut p.panel, &t.panel),
            (&mut p.ink, &t.ink),
        ] {
            if let Some(v) = value {
                *slot = hex(v)?;
            }
        }
        let stops = |list: &Vec<String>| -> Result<Vec<(f64, Rgb)>, String> {
            if list.len() < 2 {
                return Err("a gradient needs at least two colours".into());
            }
            let n = (list.len() - 1) as f64;
            list.iter().enumerate().map(|(i, c)| Ok((i as f64 / n, hex(c)?))).collect()
        };
        if let Some(l) = &t.load {
            p.load = stops(l)?;
        }
        if let Some(c) = &t.capacity {
            p.capacity = stops(c)?;
        }
        if let Some(s) = &t.series {
            p.series = s.iter().map(|c| hex(c)).collect::<Result<_, _>>()?;
            if p.series.is_empty() {
                return Err("series needs at least one colour".into());
            }
        }
        Ok(p)
    }
}

/// `"#7aa2f7"` / `"7aa2f7"` → (122, 162, 247).
pub fn hex(s: &str) -> Result<Rgb, String> {
    let h = s.trim().trim_start_matches('#');
    let bad = || format!("bad colour {s:?} (expected #rrggbb)");
    if h.len() != 6 || !h.is_ascii() {
        return Err(bad());
    }
    let c = |i: usize| u8::from_str_radix(&h[i..i + 2], 16).map_err(|_| bad());
    Ok((c(0)?, c(2)?, c(4)?))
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

/// Single-row glyphs stop at 3/4 height like the bars, so rows never merge.
pub const ROW_LEVELS: f64 = 6.0;

pub struct Theme {
    /// colours by role
    pub p: Palette,
    /// glyph of bar cells (and of their empty track in colour modes)
    pub bar: String,
    pub mode: ColorMode,
    pub ascii: bool,
    pub g: &'static Glyphs,
    /// compute load: teal → green → amber → red
    pub heat: Gradient,
    /// capacity: blue → purple → red
    pub cool: Gradient,
    /// blend the last bar cell (sub-cell precision) — needs ≥256 colours
    pub blend: bool,
    pub bar_empty: String,
    started: Instant,
}

impl Theme {
    /// Default look: the `dark` palette and the built-in glyphs.
    pub fn new(mode: ColorMode, ascii: bool) -> Self {
        Self::with(mode, ascii, Palette::dark(), None)
    }

    pub fn with(mode: ColorMode, ascii: bool, p: Palette, bar: Option<String>) -> Self {
        let g: &'static Glyphs = if ascii { &ASCII } else { &UNICODE };
        let bar = bar.filter(|b| crate::util::width(b) == 1).unwrap_or_else(|| g.bar.to_string());
        let bar_empty = if ascii {
            ".".to_string()
        } else if mode == ColorMode::Mono {
            "·".to_string()
        } else {
            bar.clone()
        };
        Theme {
            mode,
            ascii,
            g,
            heat: Gradient::new(&p.load),
            cool: Gradient::new(&p.capacity),
            blend: !ascii && matches!(mode, ColorMode::True | ColorMode::C256),
            bar,
            bar_empty,
            p,
            started: Instant::now(),
        }
    }

    /// Colour of the i-th GPU in history charts.
    pub fn series(&self, i: usize) -> Rgb {
        self.p.series[i % self.p.series.len().max(1)]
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
        matches!(self.mode, ColorMode::True | ColorMode::C256).then(|| self.c(self.p.panel))
    }

    pub fn on_panel(&self, st: Style) -> Style {
        match self.panel() {
            Some(bg) => st.bg(bg),
            None => st,
        }
    }

    pub fn status_rgb(&self, st: Status) -> Rgb {
        match st {
            Status::Up => self.p.ok,
            Status::Stale(_) => self.p.warn,
            Status::Connecting(_) => self.p.accent,
            Status::Down(_) => self.p.err,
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
            None => self.fg(self.p.faint),
            Some(t) if t >= 85.0 => self.bold(self.p.err),
            Some(t) if t >= 75.0 => self.fg(self.p.warn),
            Some(_) => self.fg(self.p.muted),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn palettes_and_overrides() {
        assert_eq!(hex("#7aa2f7"), Ok((122, 162, 247)));
        assert!(hex("#12345").is_err() && hex("zzzzzz").is_err());
        let t = ThemeConfig {
            preset: Some("light".into()),
            accent: Some("#ff0000".into()),
            load: Some(vec!["#000000".into(), "#ffffff".into()]),
            ..Default::default()
        };
        let p = Palette::from_config(&t).unwrap();
        assert_eq!((p.accent, p.ok), ((255, 0, 0), Palette::light().ok));
        assert_eq!(p.load, vec![(0.0, (0, 0, 0)), (1.0, (255, 255, 255))]);
        assert!(Palette::from_config(&ThemeConfig { preset: Some("neon".into()), ..Default::default() }).is_err());
        let th = Theme::with(ColorMode::True, false, Palette::dark(), Some("█".into()));
        assert_eq!((th.bar.as_str(), th.bar_empty.as_str()), ("█", "█"));
    }

    #[test]
    fn colour_mapping() {
        assert_eq!(rgb256((0, 0, 0)), 16);
        assert_eq!(rgb256((255, 255, 255)), 231);
        let p = Palette::dark();
        assert_eq!(rgb16(p.ok), Color::LightGreen);
        assert_eq!(rgb16(p.err), Color::LightRed);
        assert_eq!(rgb16(p.warn), Color::LightYellow);
        let g = Gradient::new(&[(0.0, (0, 0, 0)), (1.0, (200, 100, 0))]);
        assert_eq!(g.at(0.0), (0, 0, 0));
        assert_eq!(g.at(1.0), (200, 100, 0));
        assert_eq!(g.at(f64::NAN), (0, 0, 0));
    }
}
