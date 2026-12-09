//! clustertop — live CPU, RAM, /dev/shm, GPU and VRAM of every server in a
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
pub mod collector;
pub mod config;
pub mod demo;
pub mod logx;
pub mod model;
pub mod protocol;
pub mod snapshot;
pub mod spec;
pub mod term;
pub mod theme;
pub mod ui;
pub mod util;
pub mod worker;
