//! Terminal ownership: raw mode + alternate screen, always restored — on quit,
//! error, panic, SIGTERM/SIGHUP, and around Ctrl-Z suspension.

use ratatui::Terminal;
use ratatui::backend::CrosstermBackend;
use ratatui::buffer::Buffer;
use ratatui::crossterm::terminal::{
    self, BeginSynchronizedUpdate, Clear, ClearType, DisableLineWrap, EnableLineWrap, EndSynchronizedUpdate,
    EnterAlternateScreen, LeaveAlternateScreen,
};
use ratatui::crossterm::{cursor, execute, queue};
use ratatui::layout::Rect;
use std::io::{self, Stdout};
use std::sync::Mutex;
use std::sync::atomic::{AtomicBool, Ordering};

/// The TUI currently owns the terminal (the panic hook must not print then).
pub static TUI_ACTIVE: AtomicBool = AtomicBool::new(false);
/// Message of a panic that happened while the TUI was active.
pub static PANIC_MSG: Mutex<Option<String>> = Mutex::new(None);

fn enter_raw() -> io::Result<()> {
    terminal::enable_raw_mode()?;
    execute!(io::stdout(), EnterAlternateScreen, cursor::Hide, DisableLineWrap)?;
    TUI_ACTIVE.store(true, Ordering::SeqCst);
    Ok(())
}

/// Best-effort, idempotent restore of the user's terminal.
pub fn restore() {
    if TUI_ACTIVE.swap(false, Ordering::SeqCst) {
        let _ = execute!(io::stdout(), EndSynchronizedUpdate, LeaveAlternateScreen, cursor::Show, EnableLineWrap);
        let _ = terminal::disable_raw_mode();
    }
}

pub struct Tui {
    term: Terminal<CrosstermBackend<Stdout>>,
}

impl Tui {
    pub fn enter() -> io::Result<Self> {
        enter_raw()?;
        let term = match Terminal::new(CrosstermBackend::new(io::stdout())) {
            Ok(t) => t,
            Err(e) => {
                restore();
                return Err(e);
            }
        };
        let mut tui = Tui { term };
        tui.clear()?;
        Ok(tui)
    }

    /// Draw one frame as a synchronized update (no tearing where supported).
    pub fn draw(&mut self, f: impl FnOnce(&mut Buffer, Rect)) -> io::Result<()> {
        queue!(self.term.backend_mut(), BeginSynchronizedUpdate)?;
        self.term.draw(|frame| {
            let area = frame.area();
            f(frame.buffer_mut(), area)
        })?;
        execute!(self.term.backend_mut(), EndSynchronizedUpdate)
    }

    /// Wipe the screen and force a full redraw on the next frame.  (Not
    /// `Terminal::clear()`: that queries the cursor position, which some
    /// terminals and multiplexers never answer.)
    pub fn clear(&mut self) -> io::Result<()> {
        execute!(self.term.backend_mut(), Clear(ClearType::All))?;
        self.term.swap_buffers(); // previous frame := empty → everything is redrawn
        Ok(())
    }

    /// Ctrl-Z: hand the terminal back, stop, and take it again on `fg`.
    pub fn suspend(&mut self) -> io::Result<()> {
        restore();
        // SAFETY: raise() is a plain syscall; SIGTSTP keeps its default action (stop).
        unsafe {
            libc::raise(libc::SIGTSTP);
        }
        enter_raw()?;
        self.clear()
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
