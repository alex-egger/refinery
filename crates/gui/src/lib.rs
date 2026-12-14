#![forbid(unsafe_code)]

//! The native window beside the terminal: the second front-end, drawn by Blitz.
//!
//! Blitz (the Dioxus native renderer) is an optional dependency behind the `blitz` feature,
//! which the binary requires: with the feature off this crate is a small library of plain
//! data, the gate every checkout runs compiles none of the renderer, and a build of the
//! window is a command of its own (`just gui`). What the renderer is, and what was measured
//! before it came into the tree, is in `docs/BLITZ.md`.
//!
//! Submodules:
//! - `page`: The page the window shows: header, scrolling list, composer. Behind the feature.
//! - [`rows`]: The rows the static console opens with, and their count.

use std::sync::atomic::AtomicBool;

#[cfg(feature = "blitz")]
pub mod page;
pub mod rows;

/// Set by the binary before the window opens when it was started with `--smoke`: the page
/// then exits by itself once it is mounted, so a check can run the window with nobody there
/// to close it.
pub static SMOKE: AtomicBool = AtomicBool::new(false);
