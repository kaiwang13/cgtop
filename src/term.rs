//! Terminal ownership: raw mode + alternate screen (+ mouse reporting), always
//! restored — on quit, error, panic, SIGTERM/SIGHUP, and around Ctrl-Z suspension.
//!
//! Only the newest frame is sent.  Each frame ends with a status query whose
//! answer (see `input`) tells that the terminal has processed it, and no new
//! frame goes out before that: a terminal that falls behind (VS Code or Cursor
//! with a busy window or a slow link, which buffer up to 100,000 characters)
//! gets the current state whenever it is ready for more, never a backlog of
//! old frames to work through first.  Writes go through a thread of their
//! own, so a terminal that does not read at all (their client asleep or
//! disconnected) never blocks the event loop: keys, signals and server data
//! keep being handled and memory stays flat.

use ratatui::Terminal;
use ratatui::backend::CrosstermBackend;
use ratatui::buffer::Buffer;
use ratatui::crossterm::event::DisableMouseCapture;
use ratatui::crossterm::terminal::{
    self, BeginSynchronizedUpdate, Clear, ClearType, DisableLineWrap, EnableLineWrap, EndSynchronizedUpdate,
    EnterAlternateScreen, LeaveAlternateScreen,
};
use ratatui::crossterm::{cursor, queue};
use ratatui::layout::Rect;
use std::cell::RefCell;
use std::io::{self, Write};
use std::rc::Rc;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::mpsc::{self, Sender};
use std::sync::{Arc, Mutex, OnceLock};
use std::thread;
use std::time::{Duration, Instant};

/// The TUI currently owns the terminal (the panic hook must not print then).
pub static TUI_ACTIVE: AtomicBool = AtomicBool::new(false);
/// Message of a panic that happened while the TUI was active.
pub static PANIC_MSG: Mutex<Option<String>> = Mutex::new(None);
/// Report mouse clicks and the wheel while the TUI is active.
static MOUSE: AtomicBool = AtomicBool::new(false);
/// How long quitting waits for a terminal that stopped reading.
const LAST_WORDS: Duration = Duration::from_secs(1);

/// Sent after each frame: "device status report", answered with `ESC [ 0 n`
/// once the terminal has processed everything before it (every terminal and
/// multiplexer answers it).
const QUERY: &[u8] = b"\x1b[5n";
/// At most this many frames are on their way to the screen.  One: a second
/// one only adds its own transfer time to the lag of a slow terminal, and a
/// healthy one answers long before the next frame is due anyway.
const IN_FLIGHT: usize = 1;
/// Answers this late count as lost (a multiplexer detached, …): send again, so
/// the display never freezes.
const ANSWER_TIMEOUT: Duration = Duration::from_secs(3);
/// Frames whose query the terminal has not answered yet.
static UNANSWERED: AtomicUsize = AtomicUsize::new(0);
/// The terminal answers queries; until it has, frames are not paced.
static ANSWERS: AtomicBool = AtomicBool::new(false);

/// Called each time the terminal took output or answered (wakes the event loop).
type Wake = Box<dyn Fn() + Send>;

/// The writer thread and what the rest of the program sees of it.
struct Writer {
    tx: Mutex<Sender<Vec<u8>>>,
    /// chunks handed over but not yet accepted by the terminal
    pending: Arc<AtomicUsize>,
    /// a write failed: the terminal is gone
    failed: Arc<AtomicBool>,
    wake: Mutex<Option<Wake>>,
}

static WRITER: OnceLock<Writer> = OnceLock::new();

fn writer() -> &'static Writer {
    WRITER.get_or_init(|| {
        let (tx, rx) = mpsc::channel::<Vec<u8>>();
        let w = Writer { tx: Mutex::new(tx), pending: Arc::default(), failed: Arc::default(), wake: Mutex::default() };
        let (pending, failed) = (w.pending.clone(), w.failed.clone());
        let spawned = thread::Builder::new().name("ct-term".into()).spawn(move || {
            for chunk in rx {
                let written = {
                    let mut out = io::stdout().lock();
                    out.write_all(&chunk).and_then(|()| out.flush())
                };
                if written.is_err() {
                    failed.store(true, Ordering::SeqCst);
                }
                pending.fetch_sub(1, Ordering::SeqCst);
                wake();
            }
        });
        if spawned.is_err() {
            w.failed.store(true, Ordering::SeqCst);
        }
        w
    })
}

/// Hand bytes to the writer thread; never blocks.
fn send(bytes: Vec<u8>) {
    let w = writer();
    w.pending.fetch_add(1, Ordering::SeqCst);
    let sent = w.tx.lock().map_err(drop).and_then(|tx| tx.send(bytes).map_err(drop));
    if sent.is_err() {
        w.pending.fetch_sub(1, Ordering::SeqCst);
        w.failed.store(true, Ordering::SeqCst);
    }
}

fn wake() {
    if let Some(wake) = WRITER.get().and_then(|w| w.wake.lock().ok()).as_deref().and_then(Option::as_ref) {
        wake();
    }
}

/// The terminal answered a status query: one more frame has reached it.
pub fn answered() {
    let mut n = UNANSWERED.load(Ordering::SeqCst);
    while n > 0 {
        match UNANSWERED.compare_exchange_weak(n, n - 1, Ordering::SeqCst, Ordering::SeqCst) {
            Ok(_) => break,
            Err(now) => n = now,
        }
    }
    ANSWERS.store(true, Ordering::SeqCst);
    wake();
}

/// Wait until the terminal took everything handed over and answered every
/// query — answers arriving after cgtop let go would land in the shell as
/// junk.  Returns whether all output was taken (false: not within `timeout`,
/// or the terminal is gone).
fn drain(timeout: Duration) -> bool {
    let w = writer();
    let deadline = Instant::now() + timeout;
    let busy = || {
        let unanswered = ANSWERS.load(Ordering::SeqCst) && UNANSWERED.load(Ordering::SeqCst) > 0;
        (w.pending.load(Ordering::SeqCst) > 0 || unanswered) && !w.failed.load(Ordering::SeqCst)
    };
    while busy() && Instant::now() < deadline {
        thread::sleep(Duration::from_millis(5));
    }
    w.pending.load(Ordering::SeqCst) == 0 && !w.failed.load(Ordering::SeqCst)
}

fn enter_raw() -> io::Result<()> {
    terminal::enable_raw_mode()?;
    let mut seq = Vec::new();
    queue!(seq, EnterAlternateScreen, cursor::Hide, DisableLineWrap)?;
    if MOUSE.load(Ordering::SeqCst) {
        // presses, releases and the wheel only (no motion events), SGR coordinates
        seq.extend_from_slice(b"\x1b[?1000h\x1b[?1006h");
    }
    send(seq);
    TUI_ACTIVE.store(true, Ordering::SeqCst);
    Ok(())
}

/// Best-effort, idempotent restore of the user's terminal.  Waits at most a
/// second for a terminal that stopped reading; returns whether the terminal
/// took everything (only then is it worth printing a message to it).
pub fn restore() -> bool {
    if !TUI_ACTIVE.swap(false, Ordering::SeqCst) {
        return WRITER.get().is_none_or(|_| drain(LAST_WORDS));
    }
    let mut seq = Vec::new();
    if MOUSE.load(Ordering::SeqCst) {
        let _ = queue!(seq, DisableMouseCapture);
    }
    let _ = queue!(seq, EndSynchronizedUpdate, LeaveAlternateScreen, cursor::Show, EnableLineWrap);
    send(seq);
    let delivered = drain(LAST_WORDS);
    let _ = terminal::disable_raw_mode();
    delivered
}

/// Where ratatui renders a frame; `Tui` hands the bytes to the writer thread.
#[derive(Clone, Default)]
struct FrameBytes(Rc<RefCell<Vec<u8>>>);

impl Write for FrameBytes {
    fn write(&mut self, buf: &[u8]) -> io::Result<usize> {
        self.0.borrow_mut().extend_from_slice(buf);
        Ok(buf.len())
    }

    fn flush(&mut self) -> io::Result<()> {
        Ok(())
    }
}

pub struct Tui {
    term: Terminal<CrosstermBackend<FrameBytes>>,
    bytes: FrameBytes,
    /// wipe the screen and redraw everything with the next frame
    full: bool,
    /// when the last frame was sent
    sent_at: Instant,
}

impl Tui {
    /// Take the terminal; `mouse` turns on click and wheel reporting.  `wake`
    /// is called (from other threads) each time the terminal took output or
    /// answered a query: a frame held back may be drawn now.  The terminal's
    /// input must be read with `input::spawn`, which passes on the answers.
    pub fn enter(mouse: bool, wake: impl Fn() + Send + 'static) -> io::Result<Self> {
        if let Ok(mut w) = writer().wake.lock() {
            *w = Some(Box::new(wake));
        }
        MOUSE.store(mouse, Ordering::SeqCst);
        enter_raw()?;
        let bytes = FrameBytes::default();
        let term = match Terminal::new(CrosstermBackend::new(bytes.clone())) {
            Ok(t) => t,
            Err(e) => {
                restore();
                return Err(e);
            }
        };
        Ok(Tui { term, bytes, full: true, sent_at: Instant::now() })
    }

    /// Draw one frame as a synchronized update (no tearing where supported) —
    /// unless the terminal is still busy with earlier ones: then nothing is
    /// drawn and `false` returned (the `wake` callback tells when to try again).
    /// An error means the terminal is gone.
    pub fn draw(&mut self, f: impl FnOnce(&mut Buffer, Rect)) -> io::Result<bool> {
        let w = writer();
        if w.failed.load(Ordering::SeqCst) {
            return Err(io::Error::new(io::ErrorKind::BrokenPipe, "the terminal stopped accepting output"));
        }
        if w.pending.load(Ordering::SeqCst) > 0 {
            return Ok(false);
        }
        if ANSWERS.load(Ordering::SeqCst) && UNANSWERED.load(Ordering::SeqCst) >= IN_FLIGHT {
            if self.sent_at.elapsed() < ANSWER_TIMEOUT {
                return Ok(false);
            }
            UNANSWERED.store(0, Ordering::SeqCst); // the answers got lost: start counting afresh
        }
        if std::mem::take(&mut self.full) {
            queue!(self.term.backend_mut(), Clear(ClearType::All))?;
            self.term.swap_buffers(); // previous frame := empty → everything is redrawn
        }
        queue!(self.term.backend_mut(), BeginSynchronizedUpdate)?;
        self.term.draw(|frame| {
            let area = frame.area();
            f(frame.buffer_mut(), area)
        })?;
        queue!(self.term.backend_mut(), EndSynchronizedUpdate)?;
        self.term.backend_mut().write_all(QUERY)?;
        UNANSWERED.fetch_add(1, Ordering::SeqCst);
        send(self.bytes.0.take());
        self.sent_at = Instant::now();
        Ok(true)
    }

    /// Wipe the screen and redraw everything with the next frame.  (Not
    /// `Terminal::clear()`: that queries the cursor position, which some
    /// terminals and multiplexers never answer.)
    pub fn clear(&mut self) {
        self.full = true;
    }

    /// Ctrl-Z: hand the terminal back, stop, and take it again on `fg`.
    pub fn suspend(&mut self) -> io::Result<()> {
        restore();
        // SAFETY: raise() is a plain syscall; SIGTSTP keeps its default action (stop).
        unsafe {
            libc::raise(libc::SIGTSTP);
        }
        enter_raw()?;
        self.clear();
        Ok(())
    }
}

impl Drop for Tui {
    fn drop(&mut self) {
        restore();
    }
}

/// While the TUI is active, panics are logged and remembered instead of being
/// printed into the alternate screen; `main` shows them after restoring.
pub fn install_panic_hook() {
    let default = std::panic::take_hook();
    std::panic::set_hook(Box::new(move |info| {
        let thread = std::thread::current().name().unwrap_or("?").to_string();
        let msg = format!("[thread {thread}] {info}");
        crate::logx::log(&format!("panic: {msg}"));
        if TUI_ACTIVE.load(Ordering::SeqCst) {
            if thread == "main" {
                if let Ok(mut m) = PANIC_MSG.lock() {
                    *m = Some(msg);
                }
            }
        } else {
            default(info);
        }
    }));
}
