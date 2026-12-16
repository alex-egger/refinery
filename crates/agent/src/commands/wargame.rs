//! `/wargame`: start a game the user referees, in the tab that asked for it.
//!
//! The scenario is a stem under `wargames/` or the path of a scenario file in the workspace.
//! The command reads it, refuses a second game while one runs in this tab, starts the machine
//! under the tab's session scope — so a side's `shell` still asks — and commits one line that
//! says what the game is and what it may cost. The machine's events reach the user through the
//! loop's game arm; the rulings the user types are handed in there too.

use ratatui::text::Line;

use refinery_base::Error;
use refinery_base::error::Context as _;
use refinery_base::{
	Result,
	dotenv::{Env, Provider},
};
use refinery_legacy_matrix_wargame::{
	engine::{Ledger, RealRunner, probe_models, spawn_game},
	game_model,
	scenario::{self, MAX_TURNS, Scenario},
	tabs,
};
use refinery_memory::{Opened, open, take_notice};
use refinery_tools::{
	session::SessionScope,
	workspace::{
		ensure_workspace_read_allowed, read_bounded_utf8, resolve_workspace_path,
		workspace_root,
	},
};
use refinery_tui::FrontEnd;
use refinery_tui::cards::{body, body_bold, muted, warn};

/// How much of a scenario file outside `wargames/` is read.
const MAX_SCENARIO_BYTES: u64 = 256 * 1024;

/// `/wargame <scenario> [--turns <n>]` starts a game in this tab. `/wargame` alone says how.
pub(super) async fn handle_wargame_command(tui: &mut dyn FrontEnd, arg: &str) -> Result<()> {
	let tab = tui.workbench().active_id();
	if tabs::running_in(tab) {
		return tui.commit_error(
			"a game is already running in this tab: `/game end` ends it where it stands, \
			 `/game log` shows the moves so far",
		);
	}
	let asked = match split_args(arg.trim()) {
		Ok(found) => found,
		Err(sentence) => return tui.commit_error(&sentence.to_string()),
	};
	if asked.name.is_empty() {
		return usage(tui);
	}
	let (mut scenario, slug) = match read_scenario(&asked.name) {
		Ok(found) => found,
		Err(sentence) => return tui.commit_error(&sentence.to_string()),
	};
	// A turn count asked for on the command line stands in for the scenario's own: the
	// game, its log and its card all read the one the tab will play.
	if let Some(turns) = asked.turns {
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
	let Some(session_env) = tabs::env() else {
		return tui.commit_error(
			"the game cannot start: the configuration this session loaded is not on hand, so \
			 the sides have no model to run on",
		);
	};
	// The model a whole game runs on is chosen once, here: it decides where every leaf of the
	// game is answered — a side, the white cell, the after-action — and whether anything a
	// leaf writes may leave this machine. A side's own model still wins over it, so a scenario
	// that names a model this game cannot reach is refused rather than played on another one.
	let env = match game_model::game_env(asked.model.as_deref(), &session_env) {
		Ok(env) => env,
		Err(sentence) => return tui.commit_error(&sentence.to_string()),
	};
	if let Err(sentence) = game_model::check_scenario(&scenario, &env) {
		return tui.commit_error(&sentence.to_string());
	}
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
		return tui.commit_error(&sentence.to_string());
	}
	let seed = refinery_legacy_matrix_wargame::engine::machine::GameSeed {
		scenario: scenario.clone(),
		slug,
		max_cost_usd: cap,
		max_tokens: token_cap,
		model: env.model.clone(),
		on_this_machine: game_model::is_local(&env),
		ledger,
		watch_minutes: env.watch.interval_minutes,
	};
	let scope = SessionScope::capture();
	let (handle, join) = spawn_game(seed, Some(store), env.clone(), Some(scope));
	tabs::install(
		tab,
		tabs::TabGame {
			handle,
			join,
			scenario,
			game_id: None,
			cap,
			token_cap,
			env,
			auto: false,
			awaiting: false,
			unruled: 0,
			running: true,
		},
	);
	// The scenario was cloned into the seed; draw the card from what the tab now holds.
	let card = tabs::with_game(tab, |game| {
		started_note(&game.scenario, game.cap, game.token_cap, &game.env)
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
	env: &Env,
) -> Vec<Line<'static>> {
	let sides = scenario
		.sides
		.iter()
		.map(|side| side.name.as_str())
		.collect::<Vec<_>>()
		.join(" vs ");
	let turns = scenario.turns;
	let mut card = vec![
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
		// What answers the leaves, and for a game on this machine what that keeps here.
		Line::from(muted(match env.provider {
			Provider::Local => "every leaf of this game is answered by the model on this \
			 machine, and the tools that fetch from the network are not mounted: nothing a \
			 side writes leaves it"
				.to_string(),
			_ => format!(
				"every leaf that names no model of its own runs on `{}`",
				env.model
			),
		})),
	];
	// A side that names a model of its own is said so here, before the game spends: the card is
	// the whole of what the user agrees to when they start one.
	let own: Vec<String> = scenario
		.sides
		.iter()
		.filter_map(|side| {
			side.model
				.as_deref()
				.map(|named| format!("`{}` on `{named}`", side.id))
		})
		.collect();
	if !own.is_empty() {
		card.push(Line::from(muted(format!(
			"the sides that name a model of their own: {}",
			own.join(", ")
		))));
	}
	card
}

/// The usage card: what `/wargame` takes.
fn usage(tui: &mut dyn FrontEnd) -> Result<()> {
	tui.commit_system_note(
		"wargame",
		vec![
			Line::from(muted(
				"`/wargame <scenario>` starts a game in this tab, and you rule it",
			)),
			Line::from(muted(
				"`<scenario>` is a stem in `wargames/` — strait, grid, berlin-1961, high-water — or the \
				   path of a scenario file in the workspace",
			)),
			Line::from(muted(
				"while it plays: `/game auto` · `/game end` · `/game log` · `/game export \
				   <file>`",
			)),
			Line::from(muted(format!(
				"`--turns <n>` after the scenario plays n turns instead of its own (1 to {MAX_TURNS})"
			))),
			Line::from(muted(
				"`--model <name>` runs the whole game on that model: `local` answers every \
				   leaf from the server on this machine, and mounts no tool that fetches",
			)),
		],
	)
}

/// What `/wargame` was asked for: the scenario, the turns to play, and the model the game
/// runs on.
#[derive(Debug)]
struct Asked {
	name: String,
	turns: Option<usize>,
	model: Option<String>,
}

/// The flags that stand after the scenario — `--turns <n>` and `--model <spec>`, as two words
/// or as one with `=` — read from the end. What is left is the scenario: a stem, or a path that
/// may hold spaces. A stem that merely ends in a flag's word (`berlin--turns`) is a stem, and
/// a flag with nothing after it is refused in words.
fn split_args(arg: &str) -> std::result::Result<Asked, Error> {
	let mut words: Vec<&str> = arg.split_whitespace().collect();
	let mut turns = None;
	let mut model = None;
	while words.len() >= 2 {
		let last = words[words.len() - 1];
		let before = words[words.len() - 2];
		if before == "--turns" {
			turns = Some(parse_turns(last)?);
			words.truncate(words.len() - 2);
			continue;
		}
		if before == "--model" {
			model = Some(last.to_string());
			words.truncate(words.len() - 2);
			continue;
		}
		if let Some(value) = last.strip_prefix("--turns=") {
			turns = Some(parse_turns(value)?);
			words.pop();
			continue;
		}
		if let Some(value) = last.strip_prefix("--model=") {
			model = Some(value.to_string());
			words.pop();
			continue;
		}
		break;
	}
	if let Some(last) = words.last()
		&& matches!(*last, "--turns" | "--model")
	{
		return Err(format!("`{last}` takes a value after it").into());
	}
	Ok(Asked {
		name: words.join(" "),
		turns,
		model,
	})
}

/// A turn count: a whole number of turns a game can run.
fn parse_turns(raw: &str) -> std::result::Result<usize, Error> {
	let raw = raw.trim();
	if raw.is_empty() || !raw.chars().all(|c| c.is_ascii_digit()) {
		return Err(format!(
			"`--turns {raw}` is not a whole number of turns, 1 to {MAX_TURNS}"
		)
		.into());
	}
	let turns: usize = raw
		.parse()
		.explained(|_| format!("`--turns {raw}` is not a whole number of turns"))?;
	if !(1..=MAX_TURNS).contains(&turns) {
		return Err(format!("`--turns {turns}`: a game runs 1 to {MAX_TURNS} turns").into());
	}
	Ok(turns)
}

/// Read the scenario the argument names: a stem under `wargames/`, or a path in the workspace.
/// The slug the game is kept under comes back beside it.
fn read_scenario(arg: &str) -> std::result::Result<(Scenario, String), Error> {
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
		.explained(|error| format!("`{arg}` cannot be read ({error})"))?;
	let text = read_bounded_utf8(&path, MAX_SCENARIO_BYTES)
		.explained(|error| format!("`{arg}` cannot be read ({error})"))?;
	let scenario = scenario::parse(&text)?;
	let slug = path
		.file_stem()
		.map(|stem| stem.to_string_lossy().into_owned())
		.unwrap_or_else(|| "game".to_string());
	Ok((scenario, slug))
}

#[cfg(test)]
mod tests;
