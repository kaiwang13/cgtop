//! cgtop — live CPU, RAM, /dev/shm, GPU and VRAM of every server in a
//! cluster, on one screen.
//!
//! Architecture (data flows left to right):
//!
//! ```text
//!  worker threads (one per host)          main thread
//!  ┌──────────────────────────────┐      ┌───────────────────────────────┐
//!  │ ssh host 'sh -s'  ◄─ bootstrap│      │ App: model of every host      │
//!  │ stdout lines ─► protocol::parse├─mpsc─► ui::draw (density ladder)     │
//!  │ reconnect / back-off / watchdog│     │ ratatui diff → terminal       │
//!  └──────────────────────────────┘      └───────────────────────────────┘
//! ```
pub mod app;
pub mod data;
pub mod input;
pub mod logx;
pub mod snapshot;
pub mod term;
pub mod ui;
pub mod util;
