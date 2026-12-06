//! `/wargame`: start a game the user referees, in the tab that asked for it.
//!
//! The scenario is a stem under `wargames/` or the path of a scenario file in the workspace.
//! The command reads it, refuses a second game while one runs in this tab, starts the machine
//! under the tab's session scope — so a side's `shell` still asks — and commits one line that
//! says what the game is and what it may cost. The machine's events reach the user through the
//! loop's game arm; the rulings the user types are handed in there too.

use ratatui::{
	style::{Modifier, Style},
	text::{Line, Span},
};

use crate::{
	Result,
	loop_v1::{
		memory::{Opened, open, take_notice},
		session::SessionScope,
		tools::workspace::{
			ensure_workspace_read_allowed, read_bounded_utf8, resolve_workspace_path,
			workspace_root,
		},
		tui::{
			InlineTui,
			theme::{ACCENT_WARN, TEXT_BODY, TEXT_MUTED},
		},
		wargame::{
			engine::spawn_game,
			scenario::{self, Scenario},
			tabs,
		},
	},
};

/// How much of a scenario file outside `wargames/` is read.
const MAX_SCENARIO_BYTES: u64 = 256 * 1024;

/// `/wargame <scenario>` starts a game in this tab. `/wargame` alone says how.
pub(super) async fn handle_wargame_command(tui: &mut InlineTui, arg: &str) -> Result<()> {
	let tab = tui.workbench().active_id();
	if tabs::running_in(tab) {
		return tui.commit_error(
			"a game is already running in this tab: `/game end` ends it where it stands, \
			 `/game log` shows the moves so far",
		);
	}
	let arg = arg.trim();
	if arg.is_empty() {
		return usage(tui);
	}
	let (scenario, slug) = match read_scenario(arg) {
		Ok(found) => found,
		Err(sentence) => return tui.commit_error(&sentence),
	};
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
	let seed = crate::loop_v1::wargame::engine::machine::GameSeed {
		spent: std::sync::Arc::new(std::sync::Mutex::new(0.0)),
		scenario: scenario.clone(),
		slug: slug.clone(),
		max_cost_usd: cap,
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
			slug,
			game_id: None,
			cap,
			auto: false,
			awaiting: false,
			unruled: 0,
			running: true,
		},
	);
	// The scenario was cloned into the seed; draw the card from what the tab now holds.
	let card = tabs::with_game(tab, |game| started_note(&game.scenario, game.cap))
		.unwrap_or_default();
	tui.commit_system_note("wargame", card)
}

/// The card a game starts with: the game, its sides, its turns, its cap, and the two sentences
/// that keep the referee and the cost honest.
pub(crate) fn started_note(scenario: &Scenario, cap: f64) -> Vec<Line<'static>> {
	let sides = scenario
		.sides
		.iter()
		.map(|side| side.name.as_str())
		.collect::<Vec<_>>()
		.join(" vs ");
	let turns = scenario.turns;
	vec![
		Line::from(vec![
			Span::styled(
				format!("\"{}\"", scenario.title),
				Style::default().fg(TEXT_BODY).add_modifier(Modifier::BOLD),
			),
			Span::styled(
				format!(
					" — {sides} · {turns} turn{} · you are the referee",
					if turns == 1 { "" } else { "s" }
				),
				Style::default().fg(TEXT_BODY),
			),
		]),
		Line::from(Span::styled(
			"after each turn it asks you to rule: `<n> ok|part|fail - reason`, one a line · \
			 `/game auto` hands the table to a white-cell leaf",
			Style::default().fg(TEXT_MUTED),
		)),
		Line::from(Span::styled(
			format!(
				"starting the game is your approval to spend: its sides run until the turns are \
				 out or they reach ${cap:.2}"
			),
			Style::default().fg(ACCENT_WARN),
		)),
	]
}

/// The usage card: what `/wargame` takes.
fn usage(tui: &mut InlineTui) -> Result<()> {
	tui.commit_system_note(
		"wargame",
		vec![
			muted("`/wargame <scenario>` starts a game in this tab, and you rule it"),
			muted(
				"`<scenario>` is a stem in `wargames/` — strait, grid, berlin-1961 — or the \
				   path of a scenario file in the workspace",
			),
			muted(
				"while it plays: `/game auto` · `/game end` · `/game log` · `/game export \
				   <file>`",
			),
		],
	)
}

fn muted(text: &str) -> Line<'static> {
	Line::from(Span::styled(
		text.to_string(),
		Style::default().fg(TEXT_MUTED),
	))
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
mod tests {
	use super::*;

	/// The started card names the game, its sides, its turns, its cap, the ruling ask, and what
	/// it may cost — the whole of what a user agrees to when they start one.
	#[test]
	fn the_started_card_says_what_the_game_is_and_what_it_may_cost() {
		let scenario = scenario::parse(
			"title = \"The Test Strait\"\nturns = 2\nsituation = \"A strait.\"\n\
			 [sides.blue]\nname = \"Bluefleet\"\nobjective = \"Move it.\"\ncan = \"Ships.\"\n\
			 cannot = \"No strikes.\"\nprivate = \"Yours.\"\n\
			 [sides.red]\nname = \"Redmar\"\nobjective = \"Stop it.\"\ncan = \"Guns.\"\n\
			 cannot = \"No mines.\"\nprivate = \"Red's.\"\n",
		)
		.expect("a valid scenario");
		let lines: Vec<String> = started_note(&scenario, 0.5)
			.iter()
			.map(|line| line.to_string())
			.collect();
		assert_eq!(lines.len(), 3, "{lines:?}");
		assert!(
			lines[0].contains(
				"\"The Test Strait\" — Bluefleet vs Redmar · 2 turns · you are the referee"
			),
			"{}",
			lines[0]
		);
		assert!(
			lines[1].contains("asks you to rule")
				&& lines[1].contains("`<n> ok|part|fail - reason`")
				&& lines[1].contains("/game auto"),
			"{}",
			lines[1]
		);
		assert!(
			lines[2].contains("approval to spend") && lines[2].contains("$0.50"),
			"{}",
			lines[2]
		);
	}

	#[test]
	fn a_stem_reads_its_file_and_a_path_reads_itself() {
		let (scenario, slug) = read_scenario("berlin-1961").expect("a shipped stem");
		assert_eq!(slug, "berlin-1961");
		assert!(
			scenario.ground_truth.is_some(),
			"the referee holds a reading"
		);
		let error = read_scenario("../outside/the-workspace").expect_err("refused");
		assert!(
			error.contains("not a scenario this workspace holds"),
			"{error}"
		);
	}
}
