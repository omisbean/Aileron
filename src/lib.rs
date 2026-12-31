pub mod app;
pub mod config;
pub mod controller;
pub mod ec;
#[cfg(windows)]
pub mod autostart;
#[cfg(windows)]
pub mod firmware;
#[cfg(windows)]
pub mod hands;
pub mod flip;
pub mod hw;
pub mod icons;
pub mod keys;
#[cfg(windows)]
pub mod log;
pub mod island;
mod look;
mod widgets;
pub mod smart;
#[cfg(windows)]
pub mod listen;
#[cfg(windows)]
pub mod tray;
#[cfg(windows)]
pub mod watch;
#[cfg(windows)]
pub mod win;
#[cfg(windows)]
pub mod paint;
#[cfg(windows)]
pub mod window;
pub mod wishes;

/// The version as people read it: 1.2 rather than 1.2.0.
pub fn version() -> &'static str {
    let v = env!("CARGO_PKG_VERSION");
    v.strip_suffix(".0").unwrap_or(v)
}
