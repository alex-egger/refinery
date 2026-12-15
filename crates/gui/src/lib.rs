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
//! - [`items`]: The conversation as the loop commits it: one `Item` per block, plain data.
//! - [`markdown`]: The model's text as Markdown, read into what the page draws.
//! - [`status`]: The facts of the deck and the status line, as plain data.
//! - [`link`]: The two channels between the loop's thread and the window's. Behind the feature.
//! - [`blocks`]: How each block of the conversation is drawn. Behind the feature.
//! - [`front`]: `GuiFrontEnd`, the front-end the loop speaks to. Behind the feature.
//! - [`page`]: The page the window shows. Behind the feature.
//! - [`style`]: The page's colours and its style strings. Behind the feature.
//! - [`drive`]: A session driven from a file, for a check with nobody at the window. Behind the feature.
//! - [`hands`]: What a driven run does at the window itself: typing, Enter, a click. Behind the feature.
//! - [`recents`]: When to ask again for the conversations saved for this workspace. Behind the feature.

use std::sync::atomic::AtomicBool;

pub mod items;
pub mod markdown;
pub mod status;

#[cfg(feature = "blitz")]
pub mod blocks;
#[cfg(feature = "blitz")]
pub mod drive;
#[cfg(feature = "blitz")]
pub mod front;
#[cfg(feature = "blitz")]
pub mod hands;
#[cfg(feature = "blitz")]
pub mod link;
#[cfg(feature = "blitz")]
pub mod page;
#[cfg(feature = "blitz")]
pub mod recents;
#[cfg(feature = "blitz")]
pub mod style;

/// Set by the binary before the window opens when it was started with `--smoke`: the page then
/// says on standard output what it is given, so a check can read that each stage was taken.
pub static SMOKE: AtomicBool = AtomicBool::new(false);

/// Set by the binary before the window opens when the session is a driven one: the page then
/// says on standard output that it mounted, which only the page can know.
pub static DRIVEN: AtomicBool = AtomicBool::new(false);
