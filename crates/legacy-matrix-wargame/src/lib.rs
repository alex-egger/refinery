#![forbid(unsafe_code)]

//! This crate is the legacy matrix game, and it is frozen since 2026-12-15: nothing more is
//! built on it. A test under `tests/` holds every file under `src/` to a manifest of hashes, so
//! an edit here fails the gate rather than landing quietly; its successor is the `usmc` family
//! under `crates/usmc/`, and new work goes there.
//!
//! The wargame: a scenario read from `wargames/<name>.toml`, its sides run as briefed runs, a
//! state machine the referee rules move by move, and the log the whole thing leaves behind.
//!
//! Nothing a game does plans a real operation: every side's instructions carry the rules that
//! say so, a move is an argument in a game, and the game is not a forecast. The ground truth of
//! a scenario never reaches a side's context; the referee is the person at the table, or — when
//! a tab hands its tables over with `/game auto` — the white-cell leaf under [`engine`]. The
//! seam for the TUI is [`engine::GameHandle`] — events to await, and rulings to hand in — and
//! the per-tab state the commands and the loop share lives under [`tabs`].

pub mod log;
// The game's machinery is the seam the TUI takes: `/wargame` starts a game through `tabs`,
// the loop awaits the machine's events through it, and `/game` rules, ends, logs and exports.
pub(crate) mod briefing;
pub mod engine;
pub mod game_model;
pub mod scenario;
pub mod tabs;
pub(crate) mod text;
pub(crate) mod tools;
/// What a game puts in the terminal's transcript, as the loop and `/game` draw it.
pub mod transcript;

#[cfg(test)]
mod tests;
