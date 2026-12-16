//! Keyboard and mouse input, read and decoded by cgtop itself.
//!
//! Every frame ends with a status query, and the terminal's answer tells that
//! it has processed the frame (see `term`).  crossterm's reader drops that
//! answer unseen (and keeps other answers in a queue that only grows), so cgtop
//! reads the terminal here: the keys and mouse reports it uses become
//! crossterm events, exactly as crossterm decodes them; answers are counted;
//! anything else is skipped whole, never mistaken for keys.

use ratatui::crossterm::event::{Event, KeyCode, KeyEvent, KeyModifiers, MouseButton, MouseEvent, MouseEventKind};
use std::io;
use std::time::{Duration, Instant};

/// An escape sequence still unfinished after this long is not coming: a lone
/// ESC is the Esc key.
const ESC_WAIT: Duration = Duration::from_millis(30);
/// Longest unfinished sequence kept (anything longer is garbage).
const MAX_SEQ: usize = 4096;

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Input {
    Event(Event),
    /// The terminal answered a status query: it has processed all output
    /// written before that query.
    Answer,
}

enum Step {
    /// The first `n` bytes make this input (`None`: nothing for cgtop).
    Done(usize, Option<Input>),
    /// The bytes so far begin a longer sequence.
    More,
}

fn key(code: KeyCode, modifiers: KeyModifiers) -> Option<Input> {
    Some(Input::Event(Event::Key(KeyEvent::new(code, modifiers))))
}

fn ctrl(c: char) -> Option<Input> {
    key(KeyCode::Char(c), KeyModifiers::CONTROL)
}

/// Incremental decoder: bytes in, inputs out.
#[derive(Default)]
pub struct Parser {
    buf: Vec<u8>,
}

impl Parser {
    /// Decode `bytes` after what came before; an unfinished sequence at the
    /// end waits for more (or for `flush`).
    pub fn feed(&mut self, bytes: &[u8]) -> Vec<Input> {
        self.buf.extend_from_slice(bytes);
        let mut out = Vec::new();
        let mut i = 0;
        while i < self.buf.len() {
            match step(&self.buf[i..]) {
                Step::Done(n, input) => {
                    out.extend(input);
                    i += n;
                }
                // runaway sequence: drop it whole (its bytes are no keys)
                Step::More if self.buf.len() - i > MAX_SEQ => i = self.buf.len(),
                Step::More => break,
            }
        }
        self.buf.drain(..i);
        out
    }

    /// Bytes of an unfinished sequence are waiting.
    pub fn pending(&self) -> bool {
        !self.buf.is_empty()
    }

    /// Nothing more came: a waiting ESC is the Esc key (what follows it is
    /// decoded on its own); a cut-off string sequence or character is dropped.
    pub fn flush(&mut self) -> Vec<Input> {
        let mut out = Vec::new();
        while !self.buf.is_empty() {
            let rest = if self.buf[0] == 0x1b {
                if matches!(self.buf.get(1), Some(b']' | b'P' | b'_' | b'^')) {
                    Vec::new() // a terminal report cut off: no keys in it
                } else {
                    out.extend(key(KeyCode::Esc, KeyModifiers::NONE));
                    self.buf[1..].to_vec()
                }
            } else {
                self.buf[1..].to_vec()
            };
            self.buf.clear();
            out.extend(self.feed(&rest));
        }
        out
    }
}

fn step(b: &[u8]) -> Step {
    let input = match b[0] {
        0x1b => return escape(b),
        b'\r' => key(KeyCode::Enter, KeyModifiers::NONE),
        b'\t' => key(KeyCode::Tab, KeyModifiers::NONE),
        0x7f => key(KeyCode::Backspace, KeyModifiers::NONE),
        0x00 => ctrl(' '),
        c @ 0x01..=0x1a => ctrl((c - 0x01 + b'a') as char),
        c @ 0x1c..=0x1f => ctrl((c - 0x1c + b'4') as char),
        _ => return utf8(b),
    };
    Step::Done(1, input)
}

/// A character; upper case ones carry SHIFT, as crossterm reports them.
fn utf8(b: &[u8]) -> Step {
    let n = match b[0] {
        0x00..=0x7f => 1,
        0xc2..=0xdf => 2,
        0xe0..=0xef => 3,
        0xf0..=0xf4 => 4,
        _ => return Step::Done(1, None),
    };
    if b.len() < n {
        return Step::More;
    }
    match std::str::from_utf8(&b[..n]).ok().and_then(|s| s.chars().next()) {
        Some(c) => {
            let m = if c.is_uppercase() { KeyModifiers::SHIFT } else { KeyModifiers::NONE };
            Step::Done(n, key(KeyCode::Char(c), m))
        }
        None => Step::Done(1, None),
    }
}

fn escape(b: &[u8]) -> Step {
    let Some(&c) = b.get(1) else { return Step::More };
    match c {
        b'[' => csi(b),
        b'O' => match b.get(2) {
            None => Step::More,
            Some(&f) => Step::Done(3, final_key(f, KeyModifiers::NONE)),
        },
        // OSC, DCS, APC, PM: terminal reports, up to BEL or ST
        b']' | b'P' | b'_' | b'^' => {
            let end = (2..b.len()).find_map(|i| match b[i] {
                0x07 => Some(i + 1),
                0x1b if b.get(i + 1) == Some(&b'\\') => Some(i + 2),
                _ => None,
            });
            end.map_or(Step::More, |n| Step::Done(n, None))
        }
        0x1b => Step::Done(1, key(KeyCode::Esc, KeyModifiers::NONE)),
        // Alt + key
        _ => match step(&b[1..]) {
            Step::Done(n, Some(Input::Event(Event::Key(mut k)))) => {
                k.modifiers |= KeyModifiers::ALT;
                Step::Done(n + 1, Some(Input::Event(Event::Key(k))))
            }
            Step::Done(n, other) => Step::Done(n + 1, other),
            Step::More => Step::More,
        },
    }
}

/// `ESC [ params final`.
fn csi(b: &[u8]) -> Step {
    if b.get(2) == Some(&b'M') {
        // X10 mouse: ESC [ M Cb Cx Cy, each byte offset by 32
        return if b.len() < 6 { Step::More } else { Step::Done(6, x10_mouse(b[3], b[4], b[5])) };
    }
    let mut end = 2;
    loop {
        match b.get(end) {
            None => return Step::More,
            Some(0x40..=0x7e) => break,
            Some(0x20..=0x3f) => end += 1,
            Some(_) => return Step::Done(end, None), // malformed: skip it, decode the rest
        }
    }
    let params = std::str::from_utf8(&b[2..end]).unwrap_or("?");
    Step::Done(end + 1, csi_input(params, b[end]))
}

fn csi_input(params: &str, fin: u8) -> Option<Input> {
    if let Some(p) = params.strip_prefix('<') {
        return matches!(fin, b'M' | b'm').then(|| sgr_mouse(p, fin == b'm')).flatten();
    }
    if params.starts_with(['?', '>', '=']) {
        return None; // device attributes, mode reports, …: answers cgtop did not ask for
    }
    // numbers; a kitty-style "5:1" counts as 5
    let nums: Vec<u16> =
        params.split(';').map(|p| p.split(':').next().and_then(|n| n.parse().ok()).unwrap_or(0)).collect();
    let mods = nums.get(1).map_or(KeyModifiers::NONE, |&m| modifiers(m));
    match fin {
        b'n' => matches!(params, "0" | "3").then_some(Input::Answer), // "ok" / "malfunction"
        b'Z' => key(KeyCode::BackTab, KeyModifiers::SHIFT),
        b'~' => tilde_key(nums[0]).and_then(|code| key(code, mods)),
        b'I' if params.is_empty() => Some(Input::Event(Event::FocusGained)),
        b'O' if params.is_empty() => Some(Input::Event(Event::FocusLost)),
        b'R' if nums.len() > 2 || nums[0] > 1 => None, // a cursor position report
        f => final_key(f, mods),
    }
}

/// Keys named by a final byte (after `CSI` or `SS3`).
fn final_key(f: u8, mods: KeyModifiers) -> Option<Input> {
    let code = match f {
        b'A' => KeyCode::Up,
        b'B' => KeyCode::Down,
        b'C' => KeyCode::Right,
        b'D' => KeyCode::Left,
        b'H' => KeyCode::Home,
        b'F' => KeyCode::End,
        b'P' => KeyCode::F(1),
        b'Q' => KeyCode::F(2),
        b'R' => KeyCode::F(3),
        b'S' => KeyCode::F(4),
        _ => return None,
    };
    key(code, mods)
}

fn tilde_key(n: u16) -> Option<KeyCode> {
    let f = |k: u16| Some(KeyCode::F(k as u8));
    match n {
        1 | 7 => Some(KeyCode::Home),
        2 => Some(KeyCode::Insert),
        3 => Some(KeyCode::Delete),
        4 | 8 => Some(KeyCode::End),
        5 => Some(KeyCode::PageUp),
        6 => Some(KeyCode::PageDown),
        11..=15 => f(n - 10),
        17..=21 => f(n - 11),
        23..=26 => f(n - 12),
        28..=29 => f(n - 15),
        31..=34 => f(n - 17),
        _ => None, // e.g. 200/201: pasted text markers
    }
}

/// `1 + bits` of SHIFT, ALT, CONTROL, SUPER, HYPER, META.
fn modifiers(m: u16) -> KeyModifiers {
    let bits = m.saturating_sub(1);
    [
        KeyModifiers::SHIFT,
        KeyModifiers::ALT,
        KeyModifiers::CONTROL,
        KeyModifiers::SUPER,
        KeyModifiers::HYPER,
        KeyModifiers::META,
    ]
    .iter()
    .enumerate()
    .filter(|(i, _)| bits & (1 << i) != 0)
    .fold(KeyModifiers::NONE, |acc, (_, &m)| acc | m)
}

fn mouse_kind(cb: u16) -> Option<(MouseEventKind, KeyModifiers)> {
    use MouseButton::{Left, Middle, Right};
    let button = (cb & 0b11) | ((cb & 0b1100_0000) >> 4);
    let kind = match (button, cb & 0b10_0000 != 0) {
        (0, false) => MouseEventKind::Down(Left),
        (1, false) => MouseEventKind::Down(Middle),
        (2, false) => MouseEventKind::Down(Right),
        (0, true) => MouseEventKind::Drag(Left),
        (1, true) => MouseEventKind::Drag(Middle),
        (2, true) => MouseEventKind::Drag(Right),
        (3, false) => MouseEventKind::Up(Left),
        (3..=5, true) => MouseEventKind::Moved,
        (4, false) => MouseEventKind::ScrollUp,
        (5, false) => MouseEventKind::ScrollDown,
        (6, false) => MouseEventKind::ScrollLeft,
        (7, false) => MouseEventKind::ScrollRight,
        _ => return None,
    };
    let mut m = KeyModifiers::NONE;
    for (bit, flag) in [(4, KeyModifiers::SHIFT), (8, KeyModifiers::ALT), (16, KeyModifiers::CONTROL)] {
        if cb & bit != 0 {
            m |= flag;
        }
    }
    Some((kind, m))
}

fn mouse(kind: MouseEventKind, modifiers: KeyModifiers, x: u16, y: u16) -> Option<Input> {
    let (column, row) = (x.checked_sub(1)?, y.checked_sub(1)?); // 1-based
    Some(Input::Event(Event::Mouse(MouseEvent { kind, column, row, modifiers })))
}

/// `ESC [ < Cb ; Cx ; Cy M` (press) or `… m` (release).
fn sgr_mouse(p: &str, release: bool) -> Option<Input> {
    let mut n = p.split(';').map(|s| s.parse::<u16>().ok());
    let (cb, x, y) = (n.next()??, n.next()??, n.next()??);
    let (kind, m) = mouse_kind(cb)?;
    let kind = match kind {
        MouseEventKind::Down(b) if release => MouseEventKind::Up(b),
        k => k,
    };
    mouse(kind, m, x, y)
}

fn x10_mouse(cb: u8, x: u8, y: u8) -> Option<Input> {
    let (kind, m) = mouse_kind(u16::from(cb.checked_sub(32)?))?;
    mouse(kind, m, u16::from(x.saturating_sub(32)), u16::from(y.saturating_sub(32)))
}

enum Read {
    Bytes(usize),
    /// nothing arrived within the wait
    Quiet,
    /// the terminal is gone
    Closed,
}

/// Read the terminal; with `wait`, give up after that long.
fn read(buf: &mut [u8], wait: Option<Duration>) -> Read {
    let fd = libc::STDIN_FILENO;
    if let Some(wait) = wait {
        let deadline = Instant::now() + wait;
        loop {
            let left = deadline.saturating_duration_since(Instant::now());
            let mut p = libc::pollfd { fd, events: libc::POLLIN, revents: 0 };
            // SAFETY: one valid pollfd, owned by this frame.
            let r = unsafe { libc::poll(&mut p, 1, left.as_millis() as libc::c_int) };
            if r > 0 {
                break;
            }
            if r == 0 || io::Error::last_os_error().kind() != io::ErrorKind::Interrupted {
                return Read::Quiet;
            }
        }
    }
    loop {
        // SAFETY: reads at most `buf.len()` bytes into `buf`.
        let n = unsafe { libc::read(fd, buf.as_mut_ptr().cast(), buf.len()) };
        if n > 0 {
            return Read::Bytes(n as usize);
        }
        if n < 0 && io::Error::last_os_error().kind() == io::ErrorKind::Interrupted {
            continue;
        }
        return Read::Closed; // end of input, or EIO: the terminal hung up
    }
}

/// Read the terminal on a thread of its own: keys and mouse reports go to
/// `on_event` (false stops reading), answers to status queries to
/// `term::answered`; `on_gone` runs when the terminal goes away.
pub fn spawn(on_event: impl Fn(Event) -> bool + Send + 'static, on_gone: impl FnOnce() + Send + 'static) {
    let _ = std::thread::Builder::new().name("ct-input".into()).spawn(move || {
        let mut parser = Parser::default();
        let mut buf = [0u8; 4096];
        loop {
            let wait = parser.pending().then_some(ESC_WAIT);
            let inputs = match read(&mut buf, wait) {
                Read::Bytes(n) => parser.feed(&buf[..n]),
                Read::Quiet => parser.flush(),
                Read::Closed => return on_gone(),
            };
            for input in inputs {
                match input {
                    Input::Answer => crate::term::answered(),
                    Input::Event(ev) => {
                        if !on_event(ev) {
                            return;
                        }
                    }
                }
            }
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    fn k(code: KeyCode, m: KeyModifiers) -> Input {
        Input::Event(Event::Key(KeyEvent::new(code, m)))
    }

    fn plain(code: KeyCode) -> Input {
        k(code, KeyModifiers::NONE)
    }

    fn all(bytes: &[u8]) -> Vec<Input> {
        let mut p = Parser::default();
        let mut out = p.feed(bytes);
        out.extend(p.flush());
        out
    }

    fn click(kind: MouseEventKind, column: u16, row: u16) -> Input {
        Input::Event(Event::Mouse(MouseEvent { kind, column, row, modifiers: KeyModifiers::NONE }))
    }

    #[test]
    fn keys_decode_as_crossterm_does() {
        let shift = KeyModifiers::SHIFT;
        let ctl = KeyModifiers::CONTROL;
        let cases: Vec<(&[u8], Input)> = vec![
            (b"q", plain(KeyCode::Char('q'))),
            (b"Q", k(KeyCode::Char('Q'), shift)),
            (b"?", plain(KeyCode::Char('?'))),
            (b" ", plain(KeyCode::Char(' '))),
            ("é".as_bytes(), plain(KeyCode::Char('é'))),
            (b"\r", plain(KeyCode::Enter)),
            (b"\t", plain(KeyCode::Tab)),
            (b"\x7f", plain(KeyCode::Backspace)),
            (b"\x03", k(KeyCode::Char('c'), ctl)),
            (b"\x0c", k(KeyCode::Char('l'), ctl)),
            (b"\x1a", k(KeyCode::Char('z'), ctl)),
            (b"\x00", k(KeyCode::Char(' '), ctl)),
            (b"\x1b[A", plain(KeyCode::Up)),
            (b"\x1b[B", plain(KeyCode::Down)),
            (b"\x1b[C", plain(KeyCode::Right)),
            (b"\x1b[D", plain(KeyCode::Left)),
            (b"\x1bOA", plain(KeyCode::Up)),
            (b"\x1b[H", plain(KeyCode::Home)),
            (b"\x1b[F", plain(KeyCode::End)),
            (b"\x1bOH", plain(KeyCode::Home)),
            (b"\x1b[1~", plain(KeyCode::Home)),
            (b"\x1b[4~", plain(KeyCode::End)),
            (b"\x1b[5~", plain(KeyCode::PageUp)),
            (b"\x1b[6~", plain(KeyCode::PageDown)),
            (b"\x1b[3~", plain(KeyCode::Delete)),
            (b"\x1b[Z", k(KeyCode::BackTab, shift)),
            (b"\x1bOP", plain(KeyCode::F(1))),
            (b"\x1b[11~", plain(KeyCode::F(1))),
            (b"\x1b[24~", plain(KeyCode::F(12))),
            (b"\x1b[1;5A", k(KeyCode::Up, ctl)),
            (b"\x1b[1;2D", k(KeyCode::Left, shift)),
            (b"\x1b[5;5~", k(KeyCode::PageUp, ctl)),
            (b"\x1bq", k(KeyCode::Char('q'), KeyModifiers::ALT)),
            (b"\x1b", plain(KeyCode::Esc)),
        ];
        for (bytes, want) in cases {
            assert_eq!(all(bytes), vec![want], "{bytes:?}");
        }
    }

    #[test]
    fn mouse_reports() {
        use MouseEventKind::*;
        assert_eq!(all(b"\x1b[<0;10;5M"), vec![click(Down(MouseButton::Left), 9, 4)]);
        assert_eq!(all(b"\x1b[<0;10;5m"), vec![click(Up(MouseButton::Left), 9, 4)]);
        assert_eq!(all(b"\x1b[<64;1;1M"), vec![click(ScrollUp, 0, 0)]);
        assert_eq!(all(b"\x1b[<65;200;60M"), vec![click(ScrollDown, 199, 59)]);
        assert_eq!(all(b"\x1b[M #%"), vec![click(Down(MouseButton::Left), 2, 4)], "X10 encoding");
        let ctl_click = Input::Event(Event::Mouse(MouseEvent {
            kind: Down(MouseButton::Left),
            column: 0,
            row: 0,
            modifiers: KeyModifiers::CONTROL,
        }));
        assert_eq!(all(b"\x1b[<16;1;1M"), vec![ctl_click]);
    }

    #[test]
    fn answers_are_counted_and_other_reports_skipped() {
        let q = plain(KeyCode::Char('q'));
        assert_eq!(all(b"\x1b[0n"), vec![Input::Answer]);
        assert_eq!(all(b"a\x1b[0nb"), vec![plain(KeyCode::Char('a')), Input::Answer, plain(KeyCode::Char('b'))]);
        // replies to queries cgtop never sends, and terminal strings: no keys from them
        for junk in [
            &b"\x1b[?1;2c"[..],
            b"\x1b[?2026;2$y",
            b"\x1b[>0;276;0c",
            b"\x1b[12;40R",
            b"\x1b]11;rgb:1e1e/1e1e/1e1e\x07",
            b"\x1b]11;rgb:0/0/0\x1b\\",
            b"\x1bP>|xterm(388)\x1b\\",
            b"\x1b[200~",
        ] {
            let mut bytes = junk.to_vec();
            bytes.push(b'q');
            assert_eq!(all(&bytes), vec![q.clone()], "{junk:?}");
        }
    }

    #[test]
    fn sequences_split_across_reads() {
        let mut p = Parser::default();
        assert!(p.feed(b"\x1b").is_empty());
        assert!(p.feed(b"[").is_empty());
        assert!(p.feed(b"<0;3").is_empty());
        assert!(p.pending());
        assert_eq!(p.feed(b";4M\x1b[0"), vec![click(MouseEventKind::Down(MouseButton::Left), 2, 3)]);
        assert_eq!(p.feed(b"n"), vec![Input::Answer]);
        assert!(!p.pending());
        // a multi-byte character cut in two
        let e = "é".as_bytes();
        assert!(p.feed(&e[..1]).is_empty());
        assert_eq!(p.feed(&e[1..]), vec![plain(KeyCode::Char('é'))]);
    }

    #[test]
    fn a_lone_esc_is_the_esc_key() {
        let mut p = Parser::default();
        assert!(p.feed(b"\x1b").is_empty(), "could still become a sequence");
        assert_eq!(p.flush(), vec![plain(KeyCode::Esc)]);
        // Esc, then '[' typed after the wait
        let mut p = Parser::default();
        p.feed(b"\x1b[");
        assert_eq!(p.flush(), vec![plain(KeyCode::Esc), plain(KeyCode::Char('['))]);
        // two Esc presses
        assert_eq!(all(b"\x1b\x1b"), vec![plain(KeyCode::Esc), plain(KeyCode::Esc)]);
        // a terminal report cut off yields no keys
        let mut p = Parser::default();
        p.feed(b"\x1b]11;rgb:1e");
        assert!(p.flush().is_empty());
    }

    #[test]
    fn garbage_never_stalls_the_decoder() {
        let mut bytes = vec![0xff, 0xc3, b'x', 0x80];
        bytes.extend_from_slice(b"\x1b[1;5\x01q");
        let got = all(&bytes);
        assert!(got.contains(&plain(KeyCode::Char('x'))), "{got:?}");
        assert_eq!(got.last(), Some(&plain(KeyCode::Char('q'))), "{got:?}");
        // an endless unfinished sequence is given up on
        let mut p = Parser::default();
        let mut long = b"\x1b]".to_vec();
        long.extend(std::iter::repeat_n(b'x', MAX_SEQ + 10));
        p.feed(&long);
        assert!(p.buf.len() <= MAX_SEQ + 1);
    }
}
