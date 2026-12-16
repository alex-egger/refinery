//! `refinery wargame`: the games in the memory file, from a shell.
//!
//! It opens the same file a run does, for the workspace it is called from. `--list` names the
//! games, `--show` prints one as the Markdown log it is or, with `--json`, as the same log
//! structured, and `--export` writes that log to a file — the structured one when the file is
//! named `.json`. Starting a game is the TUI's; a game a shell can see has already been played.

use std::path::Path;
use std::process::ExitCode;
use std::sync::Arc;

use refinery_base::Result;
use refinery_base::error::Context as _;
use refinery_legacy_matrix_wargame::log;
use refinery_memory::{GameRow, Store, memory_file};
use refinery_tools::workspace::WORKSPACE_ROOT;

const HELP: &str = "refinery wargame: the games that have been played\n  \
	refinery wargame --list                      the games in the file, latest first\n  \
	refinery wargame --show <id|slug> [--json]   one game's log, as Markdown or as JSON\n  \
	refinery wargame --export <id|slug> <file>   the same log, written to a file; a `.json` file gets the JSON\n\n\
	The file is the one a run keeps for this workspace, the current directory.";

/// The most `list` shows.
const SHOWN: usize = 20;

/// Run `refinery wargame`. The code is the process's.
pub fn run_wargame_cli(args: &[String]) -> ExitCode {
	if args
		.first()
		.is_some_and(|arg| matches!(arg.as_str(), "--help" | "-h" | "help"))
	{
		refinery_base::out::print(&format!("{HELP}\n"));
		return ExitCode::SUCCESS;
	}
	// The arguments are checked before the file is opened, so a mistyped command costs nothing.
	let Some(command) = command(args) else {
		eprintln!("{HELP}");
		return ExitCode::FAILURE;
	};
	let runtime = match tokio::runtime::Builder::new_current_thread()
		.enable_all()
		.build()
	{
		Ok(runtime) => runtime,
		Err(error) => {
			eprintln!("refinery wargame: {error}");
			return ExitCode::FAILURE;
		}
	};
	match runtime.block_on(run_on_file(command)) {
		Ok(code) => code,
		Err(error) => {
			eprintln!("refinery wargame: {error}");
			ExitCode::FAILURE
		}
	}
}

async fn run_on_file(command: Command) -> Result<ExitCode> {
	let host = WORKSPACE_ROOT.to_string_lossy().into_owned();
	let store = Arc::new(Store::open(&memory_file(), &host).await?);
	match command {
		Command::List => {
			let games = store.recent_games(SHOWN).await.unwrap_or_default();
			if games.is_empty() {
				refinery_base::out::print(
					"no game is kept yet: one is started from the TUI\n",
				);
				return Ok(ExitCode::SUCCESS);
			}
			let mut said = String::new();
			for game in games {
				said.push_str(&format!(
					"#{} {} `{}` — {}, {}\n",
					game.id,
					game.slug,
					game.title,
					if game.finished_at.is_empty() {
						"in play".to_string()
					} else if game.stop_reason.is_empty() {
						"finished".to_string()
					} else {
						game.stop_reason.clone()
					},
					refinery_memory::date_of(&game.started_at).unwrap_or(""),
				));
			}
			refinery_base::out::print(&said);
		}
		Command::Show { game: named, json } => {
			let Some(game) = find_game(&store, &named).await? else {
				return Ok(ExitCode::FAILURE);
			};
			if json {
				let text = log::render_game_json(&store, &game)
					.await
					.context(format!("cannot render game #{}", game.id))?;
				refinery_base::out::print(&format!("{text}\n"));
			} else {
				refinery_base::out::print(&log::render_game(&store, &game).await);
			}
		}
		Command::Export { game: named, file } => {
			let Some(game) = find_game(&store, &named).await? else {
				return Ok(ExitCode::FAILURE);
			};
			log::export_game_file(&store, &game, Path::new(&file))
				.await
				.context(format!("cannot write '{file}'"))?;
			let kind = if log::is_json_path(Path::new(&file)) {
				"JSON"
			} else {
				"Markdown"
			};
			refinery_base::out::print(&format!(
				"wrote {} as {kind} (game #{}, {})\n",
				file, game.id, game.title
			));
		}
	}
	Ok(ExitCode::SUCCESS)
}

/// What `refinery wargame` was asked to do.
#[derive(Debug, PartialEq)]
enum Command {
	List,
	/// One game's log, the structured one when `--json` was given.
	Show {
		game: String,
		json: bool,
	},
	/// One game's log, written to a file.
	Export {
		game: String,
		file: String,
	},
}

/// The command in the arguments, or `None` for what `refinery wargame` does not do.
fn command(args: &[String]) -> Option<Command> {
	match (args.first()?.as_str(), args.len()) {
		("list", _) => Some(Command::List),
		("show", 2) => Some(Command::Show {
			game: args[1].clone(),
			json: false,
		}),
		("show", 3) if args[2] == "--json" => Some(Command::Show {
			game: args[1].clone(),
			json: true,
		}),
		("export", 3) => Some(Command::Export {
			game: args[1].clone(),
			file: args[2].clone(),
		}),
		_ => None,
	}
}

/// The game a name or a number names: a number is a game's number, a word its slug's latest.
async fn find_game(store: &Arc<Store>, name: &str) -> Result<Option<GameRow>> {
	let found = match name.trim().trim_start_matches('#').parse::<i64>() {
		Ok(id) => store.game_by_id(id).await.kept()?,
		Err(_) => store.latest_game_by_slug(name.trim()).await.kept()?,
	};
	if found.is_none() {
		eprintln!("refinery wargame: there is no game `{name}` in this workspace's file");
	}
	Ok(found)
}

#[cfg(test)]
mod tests;
