//! The data side — everything about *getting* and *interpreting* cluster state,
//! with no knowledge of how it is drawn:
//!
//! * [`spec`], [`config`]: what to watch and how;
//! * [`collector`], [`worker`], [`demo`]: where samples come from (SSH sessions
//!   running the in-memory collector, or the simulator);
//! * [`protocol`]: the wire format;
//! * [`model`]: per-host state and history;
//! * [`view`]: display-ready facts derived from the model (texts, fractions,
//!   classifications, totals, process ordering) — the contract the UI renders.
//!
//! The UI (`crate::ui`) depends on this module, never the other way round, so
//! the look can change freely without touching collection or interpretation.
pub mod collector;
pub mod config;
pub mod demo;
pub mod model;
pub mod protocol;
pub mod spec;
pub mod view;
pub mod worker;
