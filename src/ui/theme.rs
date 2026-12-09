//! The look: colours by role, how gauges use colour, glyphs, and terminal
//! colour-capability handling.  Colours are kept as RGB (gauges blend them) and
//! converted per terminal mode.

use crate::data::config::ThemeConfig;
use crate::data::model::Status;
use ratatui::style::{Color, Modifier, Style};
use std::time::Instant;

pub type Rgb = (u8, u8, u8);

/// Every colour the UI uses, by role.  Renderers never name a colour directly,
/// so a different look is a different palette (a preset, or `[theme]`
/// overrides in config.toml): no code changes.
#[derive(Clone, Debug, PartialEq)]
pub struct Palette {
    /// primary text
    pub text: Rgb,
    /// secondary text: units, details
    pub muted: Rgb,
    /// tertiary text: placeholders, hints
    pub faint: Rgb,
    pub border: Rgb,
    /// selection, key hints, title pill
    pub accent: Rgb,
    /// metric labels: CPU, MEM, chart titles
    pub label: Rgb,
    /// up, idle GPU, running process
    pub ok: Rgb,
    /// stale, warnings; solid capacity gauges from `warn_at`
    pub warn: Rgb,
    /// offline, errors; solid capacity gauges from `err_at`
    pub err: Rgb,
    /// GPU indices in the process list
    pub gpu: Rgb,
    /// VRAM figures in the process list
    pub vram: Rgb,
    /// empty part of gauges
    pub track: Rgb,
    /// header / footer / help background
    pub panel: Rgb,
    /// footer notes and messages
    pub note: Rgb,
    /// background of card title tabs
    pub tab: Rgb,
    /// text on accent backgrounds
    pub ink: Rgb,
    /// selected list row: background and text
    pub sel_bg: Rgb,
    pub sel_fg: Rgb,
    /// gauge colours for load (CPU, GPU), low → high: (position 0‥1, colour)
    pub load: Vec<(f64, Rgb)>,
    /// gauge colours for capacity (MEM, SHM, VRAM), low → high
    pub capacity: Vec<(f64, Rgb)>,
    /// one colour per GPU in history charts (cycled)
    pub series: Vec<Rgb>,
}

/// How gauges use colour.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Gauges {
    /// One colour per gauge, from its gradient at the value; capacity gauges
    /// (MEM, SHM, VRAM) turn `warn` from `warn_at` and `err` from `err_at`
    /// (fractions).  Numbers stay neutral unless they alert.
    Solid { warn_at: f64, err_at: f64 },
    /// Cells coloured along the gradient (calm start, hot end); numbers in the
    /// colour of their level.  The `classic` look.
    Gradient,
}

/// How history (sparklines, area charts, curves) is drawn.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum History {
    /// solid shapes: block sparklines fading with age, area charts with a crisp
    /// top edge and a fill fading to the baseline, per-GPU curves as solid
    /// half-block pixel lines (the default)
    Solid,
    /// braille dots: two samples per cell, smooth slopes, fills fading to the baseline
    Dots,
    /// block glyphs, one sample per cell, braille curves: the classic look
    Blocks,
}

/// A complete visual style: colours by role, how gauges use them, the gauge
/// glyph, frames and history.  Presets are looks; `[theme]` in config.toml
/// adjusts one.
#[derive(Clone, Debug, PartialEq)]
pub struct Look {
    pub p: Palette,
    pub gauges: Gauges,
    /// glyph of gauge cells; the empty part repeats it in the track colour
    pub bar: String,
    /// history sparklines blend this far (0‥1) towards the track colour, so the
    /// current gauges stand out
    pub fade: f64,
    /// card titles on tabs, inset section rules, a quiet selection frame,
    /// keycap key hints, gutters between cards, scrollbars (else the classic forms)
    pub tabs: bool,
    pub history: History,
}

impl Look {
    pub const PRESETS: [&str; 3] = ["dark", "light", "classic"];

    /// The default: neutral greys and one blue accent.  Colour means something:
    /// blue is load (brighter = busier), violet is memory, and amber/red appear
    /// only when memory runs out or something is wrong.
    pub fn dark() -> Self {
        Look {
            p: Palette {
                text: (214, 219, 227),
                muted: (139, 148, 160),
                faint: (98, 106, 118),
                border: (64, 71, 82),
                accent: (88, 166, 255),
                label: (139, 148, 160),
                ok: (87, 196, 110),
                warn: (226, 172, 64),
                err: (240, 98, 92),
                gpu: (121, 184, 255),
                vram: (180, 150, 255),
                track: (50, 56, 66),
                panel: (26, 30, 37),
                note: (139, 148, 160),
                tab: (37, 43, 53),
                ink: (14, 18, 24),
                sel_bg: (36, 54, 82),
                sel_fg: (232, 236, 242),
                load: vec![(0.0, (52, 110, 200)), (1.0, (121, 184, 255))],
                capacity: vec![(0.0, (122, 100, 205)), (1.0, (180, 150, 255))],
                series: vec![
                    (121, 184, 255),
                    (108, 204, 140),
                    (229, 186, 92),
                    (185, 152, 255),
                    (86, 204, 210),
                    (245, 132, 122),
                    (235, 132, 190),
                    (240, 152, 82),
                ],
            },
            gauges: Gauges::Solid { warn_at: 0.85, err_at: 0.95 },
            bar: "▆".into(),
            fade: 0.4,
            tabs: true,
            history: History::Solid,
        }
    }

    /// The default design with darker inks for light terminal backgrounds.
    pub fn light() -> Self {
        Look {
            p: Palette {
                text: (31, 35, 40),
                muted: (88, 96, 105),
                faint: (138, 146, 156),
                border: (208, 214, 222),
                accent: (9, 105, 218),
                label: (88, 96, 105),
                ok: (26, 127, 55),
                warn: (176, 116, 0),
                err: (207, 34, 46),
                gpu: (9, 105, 218),
                vram: (130, 80, 223),
                track: (226, 230, 236),
                panel: (241, 243, 246),
                note: (88, 96, 105),
                tab: (228, 232, 238),
                ink: (255, 255, 255),
                sel_bg: (218, 233, 252),
                sel_fg: (31, 35, 40),
                load: vec![(0.0, (120, 175, 240)), (1.0, (9, 95, 205))],
                capacity: vec![(0.0, (186, 160, 240)), (1.0, (118, 66, 214))],
                series: vec![
                    (9, 105, 218),
                    (26, 127, 55),
                    (176, 116, 0),
                    (130, 80, 223),
                    (27, 124, 131),
                    (207, 34, 46),
                    (191, 57, 137),
                    (188, 76, 0),
                ],
            },
            gauges: Gauges::Solid { warn_at: 0.85, err_at: 0.95 },
            bar: "▆".into(),
            fade: 0.4,
            tabs: true,
            history: History::Solid,
        }
    }

    /// The original look: Tokyo-Night colours, gauges coloured along their length.
    pub fn classic() -> Self {
        Look {
            p: Palette {
                text: (192, 202, 245),
                muted: (130, 139, 184),
                faint: (86, 95, 137),
                border: (59, 66, 97),
                accent: (122, 162, 247),
                label: (122, 162, 247),
                ok: (158, 206, 106),
                warn: (224, 175, 104),
                err: (247, 118, 142),
                gpu: (158, 206, 106),
                vram: (187, 154, 247),
                track: (45, 50, 74),
                panel: (30, 33, 50),
                note: (224, 175, 104),
                tab: (30, 33, 50),
                ink: (22, 22, 30),
                sel_bg: (122, 162, 247),
                sel_fg: (22, 22, 30),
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
            },
            gauges: Gauges::Gradient,
            bar: "▆".into(),
            fade: 0.0,
            tabs: false,
            history: History::Blocks,
        }
    }

    pub fn preset(name: &str) -> Option<Self> {
        match name {
            "dark" => Some(Self::dark()),
            "light" => Some(Self::light()),
            "classic" => Some(Self::classic()),
            _ => None,
        }
    }

    /// Preset plus `[theme]` overrides from the config file.
    pub fn from_config(t: &ThemeConfig) -> Result<Self, String> {
        let name = t.preset.as_deref().unwrap_or("dark");
        let mut look = Self::preset(name)
            .ok_or_else(|| format!("unknown theme preset {name:?} ({})", Self::PRESETS.join(", ")))?;
        let p = &mut look.p;
        for (slot, value) in [
            (&mut p.text, &t.text),
            (&mut p.muted, &t.muted),
            (&mut p.faint, &t.faint),
            (&mut p.border, &t.border),
            (&mut p.accent, &t.accent),
            (&mut p.label, &t.label),
            (&mut p.ok, &t.ok),
            (&mut p.warn, &t.warn),
            (&mut p.err, &t.err),
            (&mut p.gpu, &t.gpu),
            (&mut p.vram, &t.vram),
            (&mut p.track, &t.track),
            (&mut p.panel, &t.panel),
            (&mut p.note, &t.note),
            (&mut p.tab, &t.tab),
            (&mut p.ink, &t.ink),
            (&mut p.sel_bg, &t.sel_bg),
            (&mut p.sel_fg, &t.sel_fg),
        ] {
            if let Some(v) = value {
                *slot = hex(v)?;
            }
        }
        // one colour = a uniform gauge; more = evenly spaced, low → high
        let stops = |what: &str, list: &Vec<String>| -> Result<Vec<(f64, Rgb)>, String> {
            match list.len() {
                0 => Err(format!("{what} needs at least one colour")),
                1 => Ok(vec![(0.0, hex(&list[0])?)]),
                n => list.iter().enumerate().map(|(i, c)| Ok((i as f64 / (n - 1) as f64, hex(c)?))).collect(),
            }
        };
        if let Some(l) = &t.load {
            p.load = stops("load", l)?;
        }
        if let Some(c) = &t.capacity {
            p.capacity = stops("capacity", c)?;
        }
        if let Some(s) = &t.series {
            p.series = s.iter().map(|c| hex(c)).collect::<Result<_, _>>()?;
            if p.series.is_empty() {
                return Err("series needs at least one colour".into());
            }
        }
        if let Some(b) = &t.bar {
            if crate::util::width(b) != 1 {
                return Err(format!("bar = {b:?}: expected one single-width glyph"));
            }
            look.bar = b.clone();
        }
        if let Some(on) = t.tabs {
            look.tabs = on;
        }
        look.history = match t.history.as_deref() {
            None => look.history,
            Some("solid") => History::Solid,
            Some("dots") => History::Dots,
            Some("blocks") => History::Blocks,
            Some(other) => return Err(format!("history = {other:?}: expected \"solid\", \"dots\" or \"blocks\"")),
        };
        let solid = match t.gauges.as_deref() {
            None => matches!(look.gauges, Gauges::Solid { .. }),
            Some("solid") => true,
            Some("gradient") => false,
            Some(other) => return Err(format!("gauges = {other:?}: expected \"solid\" or \"gradient\"")),
        };
        look.gauges = if solid {
            let (warn0, err0) = match look.gauges {
                Gauges::Solid { warn_at, err_at } => (warn_at, err_at),
                Gauges::Gradient => (0.85, 0.95),
            };
            let pct = |v: Option<f64>, what: &str, default: f64| match v {
                None => Ok(default),
                Some(v) if (0.0..=100.0).contains(&v) => Ok(v / 100.0),
                Some(v) => Err(format!("{what} = {v}: expected a percentage 0‥100")),
            };
            let (warn_at, err_at) = (pct(t.warn_at, "warn_at", warn0)?, pct(t.err_at, "err_at", err0)?);
            if warn_at > err_at {
                return Err(format!("warn_at ({:.0}) must not exceed err_at ({:.0})", warn_at * 100.0, err_at * 100.0));
            }
            Gauges::Solid { warn_at, err_at }
        } else {
            Gauges::Gradient
        };
        Ok(look)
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
    /// Colour ramp through `stops` (position 0‥1, colour); one stop = one colour.
    pub fn new(stops: &[(f64, Rgb)]) -> Self {
        let n = 65;
        if stops.len() < 2 {
            let c = stops.first().map_or((128, 128, 128), |s| s.1);
            return Gradient { lut: vec![c; n] };
        }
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

/// Colours of one kind of gauge: load (CPU, GPU) or capacity (MEM, SHM, VRAM).
pub struct Meter {
    grad: Gradient,
    /// one colour per gauge (else coloured along the gauge)
    pub solid: bool,
    /// (from, colour), ascending: a level takes the colour of the last one it reaches
    alerts: Vec<(f64, Rgb)>,
}

impl Meter {
    fn new(stops: &[(f64, Rgb)], solid: bool, alerts: Vec<(f64, Rgb)>) -> Self {
        Meter { grad: Gradient::new(stops), solid, alerts }
    }

    /// Alert colour once level `t` (0‥1) reaches a threshold.
    pub fn alert(&self, t: f64) -> Option<Rgb> {
        self.alerts.iter().rev().find(|(from, _)| t >= *from).map(|&(_, c)| c)
    }

    /// Colour of level `t` (0‥1): sparklines, per-core strips, chart fills.
    pub fn at(&self, t: f64) -> Rgb {
        self.alert(t).unwrap_or_else(|| self.grad.at(t))
    }

    /// Colour of cell `i` of a `w`-cell gauge showing `frac`.
    pub fn cell(&self, i: i32, w: i32, frac: f64) -> Rgb {
        if self.solid { self.at(frac) } else { self.grad.at(i as f64 / (w - 1).max(1) as f64) }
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
    /// sort direction marks: descending, ascending
    pub desc: &'static str,
    pub asc: &'static str,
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
    desc: "▼",
    asc: "▲",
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
    desc: "v",
    asc: "^",
};

/// Single-row glyphs stop at 3/4 height like the bars, so rows never merge.
pub const ROW_LEVELS: f64 = 6.0;

pub struct Theme {
    /// colours by role
    pub p: Palette,
    pub gauges: Gauges,
    /// glyph of gauge cells, and of their empty track in colour modes
    pub bar: String,
    pub bar_empty: String,
    pub mode: ColorMode,
    pub ascii: bool,
    pub g: &'static Glyphs,
    /// load gauges: CPU, GPU
    pub heat: Meter,
    /// capacity gauges: MEM, SHM, VRAM
    pub cool: Meter,
    /// blend the last gauge cell (sub-cell precision) — needs ≥256 colours
    pub blend: bool,
    /// see [`Look::fade`]
    pub fade: f64,
    /// see [`Look::tabs`]
    pub tabs: bool,
    /// how history is drawn (always blocks in ASCII mode)
    pub history: History,
    started: Instant,
}

impl Theme {
    /// The default look (`dark`) with the built-in glyphs.
    pub fn new(mode: ColorMode, ascii: bool) -> Self {
        Self::with(mode, ascii, Look::dark())
    }

    pub fn with(mode: ColorMode, ascii: bool, look: Look) -> Self {
        let g: &'static Glyphs = if ascii { &ASCII } else { &UNICODE };
        let bar = if ascii || crate::util::width(&look.bar) != 1 { g.bar.to_string() } else { look.bar };
        let bar_empty = if ascii {
            ".".to_string()
        } else if mode == ColorMode::Mono {
            "·".to_string()
        } else {
            bar.clone()
        };
        let solid = matches!(look.gauges, Gauges::Solid { .. });
        let alerts = match look.gauges {
            Gauges::Solid { warn_at, err_at } => vec![(warn_at, look.p.warn), (err_at, look.p.err)],
            Gauges::Gradient => Vec::new(),
        };
        Theme {
            mode,
            ascii,
            g,
            heat: Meter::new(&look.p.load, solid, Vec::new()),
            cool: Meter::new(&look.p.capacity, solid, alerts),
            blend: !ascii && matches!(mode, ColorMode::True | ColorMode::C256),
            bar,
            bar_empty,
            gauges: look.gauges,
            fade: look.fade.clamp(0.0, 1.0),
            tabs: look.tabs,
            history: if ascii { History::Blocks } else { look.history },
            p: look.p,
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

    /// Colour of a history sample: `rgb` faded towards the track colour.
    pub fn faded(&self, rgb: Rgb) -> Rgb {
        self.toward_track(rgb, self.fade)
    }

    /// `rgb` blended `t` (0‥1) of the way to the track colour.
    pub fn toward_track(&self, rgb: Rgb, t: f64) -> Rgb {
        if t <= 0.0 {
            return rgb;
        }
        let t = t.min(1.0);
        let mix = |c: u8, k: u8| (c as f64 + (k as f64 - c as f64) * t).round() as u8;
        (mix(rgb.0, self.p.track.0), mix(rgb.1, self.p.track.1), mix(rgb.2, self.p.track.2))
    }

    /// Metric labels: CPU, MEM, chart titles.
    pub fn label(&self) -> Style {
        self.bold(self.p.label)
    }

    /// A number shown with its gauge ("56%"): the colour of its level, or, with
    /// solid gauges, neutral unless it alerts.
    pub fn value(&self, frac: f64, m: &Meter) -> Style {
        if m.solid { self.bold(m.alert(frac).unwrap_or(self.p.text)) } else { self.bold(m.at(frac)) }
    }

    /// A number in a table cell; `strong` = bold with gradient gauges.
    pub fn cell_value(&self, frac: f64, m: &Meter, strong: bool) -> Style {
        match (m.solid, m.alert(frac)) {
            (true, Some(c)) => self.bold(c),
            (true, None) => self.fg(self.p.text),
            (false, _) if strong => self.bold(m.at(frac)),
            (false, _) => self.fg(m.at(frac)),
        }
    }

    /// Units next to numbers ("%", "G", "/79.6G") are muted with solid gauges.
    pub fn dims_units(&self) -> bool {
        self.heat.solid
    }

    /// Style of the unit after a gauge number: muted, or the alert colour.
    pub fn unit(&self, frac: f64, m: &Meter) -> Style {
        match m.alert(frac) {
            Some(c) if m.solid => self.fg(c),
            _ => self.fg(self.p.muted),
        }
    }

    /// History samples per cell of sparklines and area charts: 2 in braille.
    pub fn samples_per_cell(&self) -> usize {
        if self.history == History::Dots { 2 } else { 1 }
    }

    /// A time span for labels ("1m"); rounded in the modern looks.
    pub fn span(&self, secs: u64) -> String {
        crate::util::fmt_dur(if self.tabs { crate::util::round_span(secs) } else { secs })
    }

    /// The selected row of a list.
    pub fn selected(&self) -> Style {
        if self.mode == ColorMode::Mono {
            Style::new().add_modifier(Modifier::REVERSED | Modifier::BOLD)
        } else {
            self.bold(self.p.sel_fg).bg(self.c(self.p.sel_bg))
        }
    }

    /// Help legend of the two kinds of gauges: (labels, meaning, colours).
    pub fn legend(&self) -> [(&'static str, String, &Meter); 2] {
        let (load, capacity) = match self.gauges {
            Gauges::Gradient => {
                ("load: teal > green > amber > red".to_string(), "capacity: blue > purple > red".to_string())
            }
            Gauges::Solid { warn_at, err_at } => (
                "load: brighter = busier".to_string(),
                format!("capacity: amber from {:.0}%, red from {:.0}%", warn_at * 100.0, err_at * 100.0),
            ),
        };
        [("CPU  GPU", load, &self.heat), ("MEM  SHM  VRAM", capacity, &self.cool)]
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
    fn presets_and_overrides() {
        assert_eq!(hex("#7aa2f7"), Ok((122, 162, 247)));
        assert!(hex("#12345").is_err() && hex("zzzzzz").is_err());
        for name in Look::PRESETS {
            assert!(Look::preset(name).is_some(), "{name}");
        }
        let t = ThemeConfig {
            preset: Some("light".into()),
            accent: Some("#ff0000".into()),
            sel_bg: Some("#010203".into()),
            load: Some(vec!["#000000".into(), "#ffffff".into()]),
            capacity: Some(vec!["#336699".into()]),
            bar: Some("█".into()),
            warn_at: Some(70.0),
            ..Default::default()
        };
        let l = Look::from_config(&t).unwrap();
        assert_eq!((l.p.accent, l.p.sel_bg, l.p.ok), ((255, 0, 0), (1, 2, 3), Look::light().p.ok));
        assert_eq!(l.p.load, vec![(0.0, (0, 0, 0)), (1.0, (255, 255, 255))]);
        assert_eq!(l.p.capacity, vec![(0.0, (0x33, 0x66, 0x99))]);
        assert_eq!((l.bar.as_str(), l.gauges), ("█", Gauges::Solid { warn_at: 0.7, err_at: 0.95 }));
        let classic = Look::from_config(&ThemeConfig { preset: Some("classic".into()), ..Default::default() });
        assert_eq!(classic.unwrap(), Look::classic());
        assert!(!Look::classic().tabs && Look::classic().history == History::Blocks);
        let mixed = ThemeConfig {
            preset: Some("classic".into()),
            tabs: Some(true),
            history: Some("dots".into()),
            tab: Some("#102030".into()),
            ..Default::default()
        };
        let m = Look::from_config(&mixed).unwrap();
        assert_eq!((m.tabs, m.history, m.p.tab), (true, History::Dots, (0x10, 0x20, 0x30)));
        let to_solid =
            ThemeConfig { preset: Some("classic".into()), gauges: Some("solid".into()), ..Default::default() };
        assert_eq!(Look::from_config(&to_solid).unwrap().gauges, Gauges::Solid { warn_at: 0.85, err_at: 0.95 });
        for bad in [
            ThemeConfig { preset: Some("neon".into()), ..Default::default() },
            ThemeConfig { gauges: Some("rainbow".into()), ..Default::default() },
            ThemeConfig { warn_at: Some(96.0), ..Default::default() },
            ThemeConfig { err_at: Some(120.0), ..Default::default() },
            ThemeConfig { bar: Some("██".into()), ..Default::default() },
            ThemeConfig { load: Some(vec![]), ..Default::default() },
            ThemeConfig { history: Some("lines".into()), ..Default::default() },
        ] {
            assert!(Look::from_config(&bad).is_err(), "{bad:?}");
        }
    }

    #[test]
    fn solid_gauges_alert_only_on_capacity() {
        let th = Theme::new(ColorMode::True, false);
        let p = &th.p;
        // load never alerts: a busy GPU is not a problem
        assert_eq!(th.heat.alert(1.0), None);
        assert_eq!(th.value(1.0, &th.heat), th.bold(p.text));
        // capacity: violet, then amber from 85 %, red from 95 %
        assert_eq!(th.cool.at(0.5), Gradient::new(&p.capacity).at(0.5));
        assert_eq!((th.cool.at(0.85), th.cool.at(0.97)), (p.warn, p.err));
        assert_eq!(th.value(0.9, &th.cool), th.bold(p.warn));
        assert_eq!(th.cell_value(0.2, &th.cool, true), th.fg(p.text));
        // one colour per gauge, whatever the cell
        assert_eq!(th.cool.cell(0, 20, 0.9), th.cool.cell(19, 20, 0.9));
        // classic: coloured along the gauge, numbers in the colour of their level
        let classic = Theme::with(ColorMode::True, false, Look::classic());
        assert_ne!(classic.cool.cell(0, 20, 0.9), classic.cool.cell(19, 20, 0.9));
        assert_eq!(classic.cool.alert(1.0), None);
        assert_eq!(classic.value(0.3, &classic.heat), classic.bold(classic.heat.at(0.3)));
        // history fades so the current gauge stands out; classic does not fade
        assert_ne!(th.faded(p.accent), p.accent);
        assert_eq!(classic.faded(classic.p.accent), classic.p.accent);
        // ASCII keeps ASCII gauges and block history whatever the look says
        let ascii = Theme::with(ColorMode::True, true, Look::dark());
        assert_eq!((ascii.bar.as_str(), ascii.history), ("#", History::Blocks));
        assert_eq!((th.history, classic.history), (History::Solid, History::Blocks));
        assert!(th.tabs && !classic.tabs);
    }

    #[test]
    fn colour_mapping() {
        assert_eq!(rgb256((0, 0, 0)), 16);
        assert_eq!(rgb256((255, 255, 255)), 231);
        for p in [Look::classic().p, Look::dark().p] {
            assert_eq!(rgb16(p.err), Color::LightRed);
            assert_eq!(rgb16(p.warn), Color::LightYellow);
            assert!(matches!(rgb16(p.ok), Color::LightGreen | Color::Green));
        }
        let g = Gradient::new(&[(0.0, (0, 0, 0)), (1.0, (200, 100, 0))]);
        assert_eq!(g.at(0.0), (0, 0, 0));
        assert_eq!(g.at(1.0), (200, 100, 0));
        assert_eq!(g.at(f64::NAN), (0, 0, 0));
        assert_eq!(Gradient::new(&[(0.0, (9, 9, 9))]).at(0.7), (9, 9, 9));
    }
}
