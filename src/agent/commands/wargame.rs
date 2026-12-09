//! `/wargame`: start a game the user referees, in the tab that asked for it.
//!
//! The scenario is a stem under `wargames/` or the path of a scenario file in the workspace.
//! The command reads it, refuses a second game while one runs in this tab, starts the machine
//! under the tab's session scope — so a side's `shell` still asks — and commits one line that
//! says what the game is and what it may cost. The machine's events reach the user through the
//! loop's game arm; the rulings the user types are handed in there too.

use ratatui::text::Line;

use crate::tui::cards::{body, body_bold, muted, warn};
use crate::{
	Result,
	memory::{Opened, open, take_notice},
	session::SessionScope,
	tools::workspace::{
		ensure_workspace_read_allowed, read_bounded_utf8, resolve_workspace_path,
		workspace_root,
	},
	tui::InlineTui,
	wargame::{
		engine::{Ledger, RealRunner, probe_models, spawn_game},
		scenario::{self, MAX_TURNS, Scenario},
		tabs,
	},
};

/// How much of a scenario file outside `wargames/` is read.
const MAX_SCENARIO_BYTES: u64 = 256 * 1024;

/// `/wargame <scenario> [--turns <n>]` starts a game in this tab. `/wargame` alone says how.
pub(super) async fn handle_wargame_command(tui: &mut InlineTui, arg: &str) -> Result<()> {
	let tab = tui.workbench().active_id();
	if tabs::running_in(tab) {
		return tui.commit_error(
			"a game is already running in this tab: `/game end` ends it where it stands, \
			 `/game log` shows the moves so far",
		);
	}
	let (name, turns) = match split_turns(arg.trim()) {
		Ok(found) => found,
		Err(sentence) => return tui.commit_error(&sentence),
	};
	if name.is_empty() {
		return usage(tui);
	}
	let (mut scenario, slug) = match read_scenario(name) {
		Ok(found) => found,
		Err(sentence) => return tui.commit_error(&sentence),
	};
	// A turn count asked for on the command line stands in for the scenario's own: the
	// game, its log and its card all read the one the tab will play.
	if let Some(turns) = turns {
		scenario.turns = turns;
	}
	let store = match open().await {
		Opened::Ready(store) => store,
		Opened::Off(reason) => {
			let _ = take_notice();
			return tui.commit_error(&format!(
				"the game cannot start: {reason} — the log, the rulings' record and the \
				 after-action need the memory file"
			));
		}
	};
	let Some(env) = tabs::env() else {
		return tui.commit_error(
			"the game cannot start: the configuration this session loaded is not on hand, so \
			 the sides have no model to run on",
		);
	};
	let cap = scenario.max_cost_usd.unwrap_or_else(tabs::default_cap);
	let token_cap = scenario.max_tokens.or_else(tabs::default_token_cap);
	// The game checks its models before its first turn: a model that files no move would leave
	// every table empty, and a game of empty turns is not worth starting. What the probes spend
	// is the game's own, so the ledger is made first and handed to both.
	tui.commit_system_note(
		"wargame",
		vec![Line::from(muted(
			"checking that the models call the harness's tool before the first turn…",
		))],
	)?;
	let ledger = Ledger::default();
	if let Err(sentence) =
		probe_models(&scenario, &env, &RealRunner { env: env.clone() }, &ledger).await
	{
		return tui.commit_error(&sentence);
	}
	let seed = crate::wargame::engine::machine::GameSeed {
		scenario: scenario.clone(),
		slug,
		max_cost_usd: cap,
		max_tokens: token_cap,
		ledger,
		watch_minutes: env.watch.interval_minutes,
	};
	let scope = SessionScope::capture();
	let (handle, join) = spawn_game(seed, Some(store), env, Some(scope));
	tabs::install(
		tab,
		tabs::TabGame {
			handle,
			join,
			scenario,
			game_id: None,
			cap,
			token_cap,
			auto: false,
			awaiting: false,
			unruled: 0,
			running: true,
		},
	);
	// The scenario was cloned into the seed; draw the card from what the tab now holds.
	let card = tabs::with_game(tab, |game| {
		started_note(&game.scenario, game.cap, game.token_cap)
	})
	.unwrap_or_default();
	tui.commit_system_note("wargame", card)
}

/// The card a game starts with: the game, its sides, its turns, its cap, and the two sentences
/// that keep the referee and the cost honest.
pub(crate) fn started_note(
	scenario: &Scenario,
	cap: f64,
	token_cap: Option<u64>,
) -> Vec<Line<'static>> {
	let sides = scenario
		.sides
		.iter()
		.map(|side| side.name.as_str())
		.collect::<Vec<_>>()
		.join(" vs ");
	let turns = scenario.turns;
	vec![
		Line::from(vec![
			body_bold(format!("\"{}\"", scenario.title)),
			body(format!(
				" — {sides} · {turns} turn{} · you are the referee",
				if turns == 1 { "" } else { "s" }
			)),
		]),
		Line::from(muted(
			"after each turn it asks you to rule: `<n> ok|part|fail - reason`, one a line · \
			 `/game auto` hands the table to a white-cell leaf",
		)),
		Line::from(warn(match token_cap {
			Some(tokens) => format!(
				"starting the game is your approval to spend: its sides run until the turns \
				 are out, or they reach ${cap:.2} or {tokens} tokens"
			),
			None => format!(
				"starting the game is your approval to spend: its sides run until the turns \
				 are out or they reach ${cap:.2}"
			),
		})),
	]
}

/// The usage card: what `/wargame` takes.
fn usage(tui: &mut InlineTui) -> Result<()> {
	tui.commit_system_note(
		"wargame",
		vec![
			Line::from(muted(
				"`/wargame <scenario>` starts a game in this tab, and you rule it",
			)),
			Line::from(muted(
				"`<scenario>` is a stem in `wargames/` — strait, grid, berlin-1961 — or the \
				   path of a scenario file in the workspace",
			)),
			Line::from(muted(
				"while it plays: `/game auto` · `/game end` · `/game log` · `/game export \
				   <file>`",
			)),
			Line::from(muted(format!(
				"`--turns <n>` after the scenario plays n turns instead of its own (1 to {MAX_TURNS})"
			))),
		],
	)
}

/// A trailing `--turns <n>` or `--turns=<n>`: the turns to play, and the scenario that is
/// left. A stem that merely ends in the word (`berlin--turns`) is a stem; a flag with nothing
/// after it, or with something that is not a count, is refused in words.
fn split_turns(arg: &str) -> std::result::Result<(&str, Option<usize>), String> {
	let Some((head, tail)) = arg.rsplit_once("--turns") else {
		return Ok((arg, None));
	};
	let tail = tail.trim_start_matches('=').trim();
	if tail.is_empty() {
		if head.is_empty() || head.ends_with(char::is_whitespace) {
			return Err(format!(
				"`--turns` takes a number of turns, 1 to {MAX_TURNS}"
			));
		}
		return Ok((arg, None));
	}
	if !tail.chars().all(|c| c.is_ascii_digit()) {
		return Err(format!(
			"`--turns {tail}` is not a whole number of turns, 1 to {MAX_TURNS}"
		));
	}
	let turns: usize = tail
		.parse()
		.map_err(|_| format!("`--turns {tail}` is not a whole number of turns"))?;
	if !(1..=MAX_TURNS).contains(&turns) {
		return Err(format!(
			"`--turns {turns}`: a game runs 1 to {MAX_TURNS} turns"
		));
	}
	Ok((head.trim(), Some(turns)))
}

/// Read the scenario the argument names: a stem under `wargames/`, or a path in the workspace.
/// The slug the game is kept under comes back beside it.
fn read_scenario(arg: &str) -> std::result::Result<(Scenario, String), String> {
	let name_chars = |text: &str| {
		!text.is_empty()
			&& text
				.chars()
				.all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_')
	};
	if name_chars(arg) {
		let scenario = scenario::load(&workspace_root(), arg)?;
		return Ok((scenario, arg.to_string()));
	}
	let path = resolve_workspace_path(arg).map_err(|error| {
		format!("`{arg}` is not a scenario this workspace holds ({error})")
	})?;
	ensure_workspace_read_allowed(&path)
		.map_err(|error| format!("`{arg}` cannot be read ({error})"))?;
	let text = read_bounded_utf8(&path, MAX_SCENARIO_BYTES)
		.map_err(|error| format!("`{arg}` cannot be read ({error})"))?;
	let scenario = scenario::parse(&text)?;
	let slug = path
		.file_stem()
		.map(|stem| stem.to_string_lossy().into_owned())
		.unwrap_or_else(|| "game".to_string());
	Ok((scenario, slug))
}

#[cfg(test)]
mod tests;
