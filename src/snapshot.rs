//! `--once`: serialise a rendered `Buffer` as ANSI text (or plain text).

use crate::util::width;
use ratatui::buffer::Buffer;
use ratatui::style::{Color, Modifier};

fn color(c: Color, base: u8) -> Option<String> {
    let named = |i: u8| Some(if i < 8 { (base - 8 + i).to_string() } else { (base + 52 + i - 8).to_string() });
    match c {
        Color::Reset => None,
        Color::Rgb(r, g, b) => Some(format!("{base};2;{r};{g};{b}")),
        Color::Indexed(i) => Some(format!("{base};5;{i}")),
        Color::Black => named(0),
        Color::Red => named(1),
        Color::Green => named(2),
        Color::Yellow => named(3),
        Color::Blue => named(4),
        Color::Magenta => named(5),
        Color::Cyan => named(6),
        Color::Gray => named(7),
        Color::DarkGray => named(8),
        Color::LightRed => named(9),
        Color::LightGreen => named(10),
        Color::LightYellow => named(11),
        Color::LightBlue => named(12),
        Color::LightMagenta => named(13),
        Color::LightCyan => named(14),
        Color::White => named(15),
    }
}

fn sgr(fg: Color, bg: Color, m: Modifier) -> String {
    let mut p: Vec<String> = vec!["0".into()];
    for (flag, code) in [
        (Modifier::BOLD, "1"),
        (Modifier::DIM, "2"),
        (Modifier::ITALIC, "3"),
        (Modifier::UNDERLINED, "4"),
        (Modifier::REVERSED, "7"),
    ] {
        if m.contains(flag) {
            p.push(code.into());
        }
    }
    p.extend(color(fg, 38));
    p.extend(color(bg, 48));
    format!("\x1b[{}m", p.join(";"))
}

pub fn ansi(buf: &Buffer) -> String {
    let a = buf.area;
    let mut out = String::with_capacity(a.area() as usize * 8);
    for y in a.top()..a.bottom() {
        let mut cur = None;
        let mut skip = 0;
        for x in a.left()..a.right() {
            if skip > 0 {
                skip -= 1;
                continue;
            }
            let c = &buf[(x, y)];
            let st = (c.fg, c.bg, c.modifier);
            if cur != Some(st) {
                out.push_str(&sgr(st.0, st.1, st.2));
                cur = Some(st);
            }
            out.push_str(c.symbol());
            skip = width(c.symbol()).saturating_sub(1);
        }
        out.push_str("\x1b[0m\n");
    }
    out
}

pub fn plain(buf: &Buffer) -> String {
    let a = buf.area;
    let mut out = String::new();
    for y in a.top()..a.bottom() {
        let mut line = String::new();
        let mut skip = 0;
        for x in a.left()..a.right() {
            if skip > 0 {
                skip -= 1;
                continue;
            }
            let s = buf[(x, y)].symbol();
            line.push_str(s);
            skip = width(s).saturating_sub(1);
        }
        out.push_str(line.trim_end());
        out.push('\n');
    }
    out
}
