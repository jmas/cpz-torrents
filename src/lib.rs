//! cpz-torrents: a BitTorrent client for the CardputerZero.
//!
//! Downloads and seeds torrents with librqbit on a background engine thread.
//! The SDK draws the list, details, add link and settings pages.

// Release builds abort on a panic.
#![cfg_attr(not(test), deny(clippy::unwrap_used))]

pub mod app;
pub mod config;
pub mod engine;
pub mod fake;
pub mod format;
