//! The wargame: a scenario read from `wargames/<name>.toml`, its sides run as briefed runs, a
//! state machine the referee rules move by move, and the log the whole thing leaves behind.
//!
//! Nothing a game does plans a real operation: every side's instructions carry the rules that
//! say so, a move is an argument in a game, and the game is not a forecast. The ground truth of
//! a scenario never reaches a side's context; the referee is the person at the table, or — when
//! a tab hands its tables over with `/game auto` — the white-cell leaf under [`engine`]. The
//! seam for the TUI is [`engine::GameHandle`] — events to await, and rulings to hand in — and
//! the per-tab state the commands and the loop share lives under [`tabs`].

pub(crate) mod cli;
pub(crate) mod log;
// The game's machinery is the seam the TUI takes: `/wargame` starts a game through `tabs`,
// the loop awaits the machine's events through it, and `/game` rules, ends, logs and exports.
pub(crate) mod briefing;
pub(crate) mod engine;
pub(crate) mod game_model;
pub(crate) mod scenario;
pub(crate) mod tabs;
pub(crate) mod text;
pub(crate) mod tools;

/// `refinery wargame`: the command's code is the process's.
pub fn run_wargame_cli(args: &[String]) -> std::process::ExitCode {
	cli::run(args)
}

#[cfg(test)]
mod tests;
